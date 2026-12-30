import { restartAndReconnect } from "./utils/restart";
import { displayPath } from "./utils/format";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  Check,
  ClipboardPaste,
  Download,
  Film,
  History,
  Laptop,
  ListChecks,
  Loader2,
  Lock,
  LogOut,
  Music,
  Link2,
  Settings as SettingsIcon,
  ShieldCheck,
  Smartphone,
  Disc3,
  ArrowUpRight,
  Trash2,
  Sparkles,
  Terminal,
  X,
} from "lucide-react";
import {
  applyUpdate,
  restartApplication,
  getLifecycleStatus,
  cancelJob,
  checkForUpdate,
  clearHistory,
  enqueueJob,
  getAuthStatus,
  getHealth,
  getHistory,
  getSettings,
  listJobs,
  logoutSession,
  pairDevice,
  prepareInput,
  retryJob,
  saveSettings,
  skipUpdate,
  subscribeJobEvents,
  UnauthorizedError,
} from "./api/transport";
import { StudioScreen } from "./components/StudioScreen";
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
  PrepareStep,
  StoragePreflight,
  UpdateCheckInfo,
} from "./types";
import { confidenceLabel, formatBytes, sourceLabel } from "./utils/format";
import { InspectCoordinator, isAbortError } from "./utils/inspectController";

type TabKey = "download" | "queue" | "history" | "settings";

export default function App() {
  const [tab, setTab] = useState<TabKey>("download");
  const [health, setHealth] = useState<HealthInfo | null>(null);
  const [sessionChecked, setSessionChecked] = useState(false);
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
  const [preflight, setPreflight] = useState<StoragePreflight | null>(null);
  const [prepareSteps, setPrepareSteps] = useState<PrepareStep[]>([]);
  const [inspectedQuery, setInspectedQuery] = useState("");
  const [mediaTab, setMediaTab] = useState<"video" | "audio">("video");
  const inspectCoordinatorRef = useRef(new InspectCoordinator());
  const latestQueryRef = useRef(query);
  const latestForcePlaylistRef = useRef(forcePlaylist);

  const [jobs, setJobs] = useState<JobRecord[]>([]);
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckInfo | null>(null);
  const [dismissedUpdateKey, setDismissedUpdateKey] = useState<string>(() => {
    try {
      return localStorage.getItem("protube_dismissed_update") || "";
    } catch {
      return "";
    }
  });
  const [updateBusy, setUpdateBusy] = useState(false);
  const [updateSuccessMsg, setUpdateSuccessMsg] = useState("");
  const [restartRequired,setRestartRequired]=useState(false);
  const [restarting,setRestarting]=useState(false);
  const [updateErrMsg, setUpdateErrMsg] = useState("");
  const [showManualUpdate, setShowManualUpdate] = useState(false);

  const activeJobs = useMemo(
    () =>
      jobs.filter((j) =>
        ["preparing", "queued", "downloading", "muxing", "packaging", "publishing"].includes(j.status)
      ),
    [jobs]
  );

  const primaryActive = activeJobs[0];

  const refreshUpdateStatus = async (clearDismissed = false) => {
    if (clearDismissed) {
      setDismissedUpdateKey("");
      try {
        localStorage.removeItem("protube_dismissed_update");
      } catch {
        // ignore storage errors
      }
    }
    try {
      const info = await checkForUpdate(clearDismissed);
      setUpdateInfo(info);
    } catch {
      // keep startup non-blocking if update check fails
    }
  };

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
      refreshUpdateStatus(false);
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
      })
      .finally(() => setSessionChecked(true));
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

  const handleInspect = async (
    e?: React.FormEvent,
    overrideText?: string,
    overrideForcePlaylist?: boolean
  ) => {
    e?.preventDefault();
    const text = (overrideText ?? query).trim();
    const usePlaylist = overrideForcePlaylist ?? forcePlaylist;
    if (!text) return;

    latestQueryRef.current = overrideText ?? query;
    latestForcePlaylistRef.current = usePlaylist;
    const handle = inspectCoordinatorRef.current.begin(text, usePlaylist);

    const isIgShare = text.toLowerCase().includes("instagram.com/share/");
    const isIg = text.toLowerCase().includes("instagram.com");
    setResult(null);
    setPreflight(null);
    setPrepareSteps(
      isIgShare
        ? [
            { id: "url", label: "Analyze Instagram URL", status: "in_progress" },
            { id: "share", label: "Resolve shared URL", status: "in_progress" },
            { id: "meta", label: "Extract all media items", status: "pending" },
            { id: "disk", label: "Check available storage", status: "in_progress" },
            { id: "estimate", label: "Calculate peak storage requirements", status: "pending" },
          ]
        : isIg
        ? [
            { id: "url", label: "Analyze Instagram URL", status: "in_progress" },
            { id: "meta", label: "Extract all media items", status: "in_progress" },
            { id: "disk", label: "Check available storage", status: "in_progress" },
            { id: "estimate", label: "Calculate peak storage requirements", status: "pending" },
          ]
        : [
            { id: "url", label: "Analyze media URL", status: "in_progress" },
            { id: "meta", label: "Fetching media information", status: "in_progress" },
            { id: "disk", label: "Checking available storage & sibling reservations", status: "in_progress" },
            { id: "estimate", label: "Calculating peak processing requirements", status: "pending" },
          ]
    );
    setInspectedQuery("");
    setInspecting(true);
    setInspectError("");
    try {
      const prep = await prepareInput(text, usePlaylist, handle.signal);
      if (
        !inspectCoordinatorRef.current.isCurrent(
          handle,
          latestQueryRef.current,
          latestForcePlaylistRef.current
        )
      ) {
        return;
      }
      setResult(prep.inspect);
      setPreflight(prep.preflight);
      setPrepareSteps(prep.steps || []);
      setInspectedQuery(text);
      if (prep.inspect.kind === "video") {
        setMediaTab(prep.inspect.source === "youtube_music" ? "audio" : "video");
      }
    } catch (err) {
      if (isAbortError(err)) {
        setPrepareSteps([]);
        return;
      }
      if (
        !inspectCoordinatorRef.current.isCurrent(
          handle,
          latestQueryRef.current,
          latestForcePlaylistRef.current
        )
      ) {
        return;
      }
      setPrepareSteps((prev) =>
        prev.map((s) =>
          s.status === "in_progress" ? { ...s, status: "failed" } : s
        )
      );
      if (err instanceof UnauthorizedError) {
        setPairingLocked(true);
      } else {
        setInspectError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      if (inspectCoordinatorRef.current.currentSeq() === handle.seq) {
        setInspecting(false);
      }
    }
  };

  const handlePaste = async () => {
    try {
      const text = await navigator.clipboard.readText();
      if (text) {
        latestQueryRef.current = text;
        setQuery(text);
        handleInspect(undefined, text);
      }
    } catch {
      setInspectError(
        "Paste the URL directly into the media link field. The browser could not read your clipboard."
      );
    }
  };

  const queueAndSwitch = async (req: Parameters<typeof enqueueJob>[0]) => {
    if (!result || inspectedQuery !== query.trim()) {
      setInspectError("The link changed after analysis. Click Analyze link to inspect the new URL.");
      setResult(null);
      setPreflight(null);
      return;
    }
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
      <div className="min-h-screen flex items-center justify-center p-4">
        <form
          onSubmit={handlePair}
          className="studio-panel w-full max-w-sm p-6 space-y-4"
        >
          <div className="flex items-center gap-2.5 text-lilac-400">
            <Lock className="w-5 h-5" />
            <h1 className="text-lg font-semibold text-white">
              ProTube Device Pairing
            </h1>
          </div>
          <p className="text-xs text-zinc-400">
            Enter the short-lived pairing code printed in your ProTube host terminal to connect this device.
          </p>
          <input
            type="text"
            value={pairingCodeInput}
            onChange={(e) => setPairingCodeInput(e.target.value.toUpperCase())}
            aria-label="Pairing code"
            placeholder="8-character pairing code"
            autoFocus
            className="w-full px-3.5 py-2.5 rounded-xl bg-zinc-950 border border-white/15 font-mono tracking-widest text-white focus:outline-none focus:border-lilac-500"
          />
          {pairingError && (
            <p className="text-xs text-rose-400">{pairingError}</p>
          )}
          <button
            type="submit"
            disabled={pairingBusy || !pairingCodeInput.trim()}
            className="w-full py-2.5 rounded-xl bg-lilac-600 hover:bg-lilac-500 disabled:opacity-40 text-sm font-medium text-white transition cursor-pointer"
          >
            {pairingBusy ? "Pairing..." : "Pair Device"}
          </button>
        </form>
      </div>
    );
  }

  const updateIdentity = updateInfo?.available_version
    ? `${updateInfo.available_version}@${updateInfo.remote_sha || "release"}`
    : "";
  const showUpdateBanner =
    Boolean(updateInfo?.update_available) &&
    !restartRequired && !health?.restart_required &&
    !updateInfo?.skipped &&
    (!updateIdentity || dismissedUpdateKey !== updateIdentity);

  const handleDismissUpdate = async () => {
    if (updateIdentity) {
      setDismissedUpdateKey(updateIdentity);
      try {
        localStorage.setItem("protube_dismissed_update", updateIdentity);
      } catch {
        // ignore storage errors
      }
    }
    if (updateInfo?.can_self_update && updateIdentity) {
      await skipUpdate(updateIdentity).catch(() => {});
    }
  };

  const handleApplyUpdate = async () => {
    setUpdateBusy(true);
    setUpdateErrMsg("");
    setUpdateSuccessMsg("");
    try {
      const res = await applyUpdate();
      setUpdateSuccessMsg(res.message);
      if(res.restart_required)setRestartRequired(true);
    } catch (err) {
      setUpdateErrMsg(
        err instanceof Error ? err.message : "Could not apply update."
      );
    } finally {
      setUpdateBusy(false);
    }
  };

  const handleRestart = async () => {
    if (!window.confirm("Restart ProTube now? Active downloads must finish first.")) return;
    setRestarting(true);
    try {
      await restartAndReconnect({previousVersion:health?.version||"",expectedVersion:health?.installed_version||updateInfo?.available_version,request:restartApplication,probe:getLifecycleStatus});
      window.location.reload();
    }catch(err){setUpdateErrMsg(err instanceof Error?err.message:"Restart failed. The installed update is preserved.");}
    finally{setRestarting(false);}
  };

  useEffect(()=>{
    if(health?.lan_mode || pairingLocked || updateBusy || restarting)return;
    let stopped=false;
    const poll=()=>getLifecycleStatus(AbortSignal.timeout(2000)).then(s=>{if(!stopped){setRestartRequired(s.restart_required);setHealth(previous=>previous?{...previous,restart_required:s.restart_required,installed_version:s.installed_version}:previous);}}).catch(()=>{});
    void poll();const timer=window.setInterval(poll,5000);
    return ()=>{stopped=true;window.clearInterval(timer);};
  },[health?.lan_mode,pairingLocked,updateBusy,restarting]);

  const hasListParam = query.includes("list=");
  const activePort =
    health?.port ??
    (typeof window !== "undefined" && window.location.port
      ? Number(window.location.port)
      : null);
  const portSuffix = activePort ? ` · :${activePort}` : "";
  const versionSuffix = health?.version ? ` · v${health.version}` : "";
  const sessionLabel = health
    ? (health.lan_mode ? "LAN session" : "Local session") + portSuffix + versionSuffix
    : sessionChecked
      ? "Session unavailable"
      : "Connecting";
  let studioStatus = "Ready for a link";
  if (inspecting) {
    studioStatus = "Inspecting link";
  } else if (primaryActive) {
    studioStatus = [
      primaryActive.status,
      `${Math.round(primaryActive.progress_percent)}%`,
      primaryActive.speed,
    ]
      .filter(Boolean)
      .join(" · ");
  }

  return (
    <main className="studio-app">
      <div className="studio-shell">
        <header className="studio-header">
          <ProTubeLogo />
          <nav aria-label="Workspace">
            {(
              [
                { id: "download", label: "Download", icon: Download },
                {
                  id: "queue",
                  label: activeJobs.length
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
                aria-current={tab === id ? "page" : undefined}
                onClick={() => setTab(id)}
              >
                <Icon size={15} />
                {label}
              </button>
            ))}
          </nav>
          <div className="session-status">
            <span data-connected={Boolean(health)}>
              <i />
              {sessionLabel}
            </span>
            {authStatus?.auth_required && (
              <button
                onClick={handleLogout}
                aria-label="Log out"
                title="Log out"
              >
                <LogOut size={16} />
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

        {(restartRequired || health?.restart_required) && (
          <div role="status" className="rounded-xl border border-emerald-500/40 p-4 space-y-2 text-sm">
            <p>Update installed. Restart required. This process is still running v{health?.version}. Installed: v{health?.installed_version || updateInfo?.available_version || "new version"}.</p>
            {!health?.lan_mode && <button type="button" onClick={handleRestart} disabled={restarting} className="rounded-lg bg-emerald-700 px-3 py-2 disabled:opacity-50">{restarting?"Reconnecting…":"Restart ProTube"}</button>}
            {updateErrMsg && <p role="alert">{updateErrMsg}</p>}
          </div>
        )}
        {/* Update notification banner */}
        {showUpdateBanner && updateInfo && (
          <div className="rounded-xl border border-lilac-500/35 bg-zinc-950/95 px-4 py-3.5 text-xs text-zinc-200 space-y-2.5">
            <div className="flex flex-wrap items-start justify-between gap-2">
              <div className="space-y-1">
                <p className="inline-flex items-center gap-1.5 text-sm font-semibold text-white">
                  <Sparkles className="w-4 h-4 text-lilac-400" />
                  New ProTube update available
                </p>
                <p className="text-zinc-400">
                  Installed:{" "}
                  <span className="font-mono text-zinc-200">
                    v{updateInfo.current_version}
                  </span>{" "}
                  · Available:{" "}
                  <span className="font-mono text-emerald-300">
                    v{updateInfo.available_version || "latest"}
                  </span>
                  {updateInfo.remote_sha ? ` (${updateInfo.remote_sha})` : ""}
                </p>
              </div>
              <button
                type="button"
                onClick={handleDismissUpdate}
                aria-label="Remind later"
                title="Remind later"
                className="p-1 text-zinc-500 hover:text-zinc-200 cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            {updateInfo.release_notes.length > 0 && (
              <ul className="list-disc list-inside space-y-0.5 text-zinc-300">
                {updateInfo.release_notes.map((note, idx) => (
                  <li key={idx}>{note}</li>
                ))}
              </ul>
            )}

            {updateSuccessMsg && (
              <p className="text-emerald-300 font-medium">{updateSuccessMsg}</p>
            )}
            {updateErrMsg && (
              <p className="text-rose-400">{updateErrMsg}</p>
            )}

            <div className="flex flex-wrap items-center gap-2 pt-0.5">
              {updateInfo.can_self_update ? (
                <button
                  type="button"
                  disabled={updateBusy}
                  onClick={handleApplyUpdate}
                  className="px-3 py-1.5 rounded-lg bg-lilac-600 hover:bg-lilac-500 disabled:opacity-50 text-white font-medium transition cursor-pointer"
                >
                  {updateBusy ? "Downloading & verifying..." : "Update now"}
                </button>
              ) : (
                <span className="text-[11px] text-amber-300/90">
                  Remote LAN client: apply updates from the host terminal.
                </span>
              )}
              <button
                type="button"
                onClick={handleDismissUpdate}
                className="px-3 py-1.5 rounded-lg border border-white/10 bg-zinc-900 hover:bg-zinc-800 text-zinc-300 transition cursor-pointer"
              >
                Skip / Remind later
              </button>
              <button
                type="button"
                onClick={() => setShowManualUpdate((v) => !v)}
                className="inline-flex items-center gap-1 px-3 py-1.5 rounded-lg border border-white/10 bg-zinc-900 hover:bg-zinc-800 text-zinc-300 transition cursor-pointer"
              >
                <Terminal className="w-3.5 h-3.5" />
                Manual update
              </button>
            </div>

            {showManualUpdate && (
              <div className="rounded-lg bg-black/50 border border-white/10 p-2.5 font-mono text-[11px] text-zinc-300 space-y-1">
                {(updateInfo.manual_instructions || []).map((cmd, idx) => (
                  <div key={idx}>{cmd}</div>
                ))}
              </div>
            )}
          </div>
        )}

        {tab === "download" && <StudioScreen status={studioStatus} />}
        {health?.dependencies?.some((d) => !d.ready) && (() => {
          const unready = (health.dependencies || []).filter((d) => !d.ready);
          const onlyGalleryDl = unready.length === 1 && unready[0].name === "gallery-dl";
          if (onlyGalleryDl) {
            return (
              <p role="status" className="text-sky-200/90 text-xs">
                Optional Instagram fallback (gallery-dl) is not installed — YouTube and X downloads remain ready. Run <code className="text-white">protube setup</code> on the host for full Instagram post &amp; carousel support.
              </p>
            );
          }
          return (
            <p role="status" className="text-amber-200 text-sm">
              Runtime setup needed: {unready.map((d) => d.name).join(", ")}. Run protube --doctor on the host for details.
            </p>
          );
        })()}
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
            <form onSubmit={(e) => handleInspect(e)} className="capture-panel">
              <label className="field-heading" htmlFor="media-url">
                <Link2 size={20} /> Media link
              </label>
              <div className="link-row">
                <div className="link-field">
                  <input
                    id="media-url"
                    type="url"
                    value={query}
                    onChange={(e) => {
                      const nextVal = e.target.value;
                      latestQueryRef.current = nextVal;
                      inspectCoordinatorRef.current.invalidate();
                      setQuery(nextVal);
                      setInspectError("");
                      setInspecting(false);
                      setResult(null);
                      setPreflight(null);
                      setPrepareSteps([]);
                      setInspectedQuery("");
                    }}
                    placeholder="Paste a video, post, or playlist URL"
                  />
                  <button
                    type="button"
                    onClick={handlePaste}
                    title="Paste from clipboard"
                    aria-label="Paste from clipboard"
                  >
                    <ClipboardPaste size={17} />
                  </button>
                </div>
                <button
                  className="analyze-button"
                  type="submit"
                  disabled={!query.trim()}
                >
                  {inspecting ? "Analyzing…" : "Analyze link"}
                  <ArrowUpRight size={18} />
                </button>
              </div>
              {hasListParam && (
                <label className="playlist-option">
                  <input
                    type="checkbox"
                    checked={forcePlaylist}
                    onChange={(e) => {
                      const nextPlaylist = e.target.checked;
                      latestForcePlaylistRef.current = nextPlaylist;
                      inspectCoordinatorRef.current.invalidate();
                      setForcePlaylist(nextPlaylist);
                      setInspectError("");
                      setInspecting(false);
                      setResult(null);
                      setPreflight(null);
                      setPrepareSteps([]);
                      setInspectedQuery("");
                    }}
                  />{" "}
                  Inspect full playlist
                </label>
              )}
              <div className="destination-row">
                <div
                  className="delivery-options"
                  role="group"
                  aria-label="Download destination"
                >
                  <button
                    type="button"
                    aria-pressed={delivery === "save_to_pc"}
                    onClick={() => setDelivery("save_to_pc")}
                  >
                    <Laptop size={15} />
                    Save to laptop
                  </button>
                  <button
                    type="button"
                    aria-pressed={delivery === "send_to_device"}
                    onClick={() => setDelivery("send_to_device")}
                  >
                    <Smartphone size={15} />
                    This device
                  </button>
                </div>
                <span className="save-path">
                  {delivery === "send_to_device"
                    ? "Save through this browser"
                    : settings
                      ? displayPath(settings.output_dir) +
                        (settings.organize_by_platform ? "/<Platform>" : "")
                      : "Host downloads folder"}
                </span>
              </div>
              {inspectError && (() => {
                const refUrl = "https://www.snapgram.io/instagram-story-downloader/";
                const idx = inspectError.indexOf(refUrl);
                if (idx >= 0) {
                  const before = inspectError.slice(0, idx);
                  const after = inspectError.slice(idx + refUrl.length);
                  return (
                    <p
                      role="alert"
                      className="text-xs text-rose-400 bg-rose-500/10 border border-rose-500/20 rounded-xl px-3 py-2"
                    >
                      {before}
                      <a
                        href={refUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        className="underline text-sky-300 hover:text-sky-200"
                      >
                        {refUrl}
                      </a>
                      {after}
                    </p>
                  );
                }
                return (
                  <div
                    role="alert"
                    className="text-xs text-rose-400 bg-rose-500/10 border border-rose-500/20 rounded-xl px-3 py-2 space-y-2"
                  >
                    <p className="whitespace-pre-line">{inspectError}</p>
                    {inspectError.includes("Settings -> Instagram Auth") && (
                      <button
                        type="button"
                        onClick={() => setTab("settings")}
                        className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg bg-rose-500/15 hover:bg-rose-500/25 border border-rose-400/30 text-rose-200 font-medium transition cursor-pointer"
                      >
                        <SettingsIcon className="w-3.5 h-3.5" />
                        Open Instagram Auth Settings
                      </button>
                    )}
                  </div>
                );
              })()}
              {(inspecting || (prepareSteps.length > 0 && !inspectError && !result)) && (
                <div
                  aria-live="polite"
                  className="rounded-xl border border-white/10 bg-zinc-950/90 px-3.5 py-2.5 text-xs text-zinc-300 space-y-1.5"
                >
                  {prepareSteps.map((step) => (
                    <div key={step.id} className="flex items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-2">
                        {step.status === "in_progress" ? (
                          <Loader2 className="w-3.5 h-3.5 text-lilac-400 animate-spin shrink-0" />
                        ) : step.status === "done" ? (
                          <Check className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
                        ) : step.status === "failed" ? (
                          <AlertTriangle className="w-3.5 h-3.5 text-rose-400 shrink-0" />
                        ) : (
                          <span className="inline-block w-3.5 h-3.5 rounded-full border border-zinc-600 shrink-0" />
                        )}
                        <span className={step.status === "pending" ? "text-zinc-500" : "text-zinc-200"}>
                          {step.label}
                        </span>
                      </span>
                      {step.detail && (
                        <span className="text-[11px] text-zinc-400">{step.detail}</span>
                      )}
                    </div>
                  ))}
                </div>
              )}
            </form>

            {preflight && result && (
              <div className="rounded-xl border border-white/10 bg-zinc-950/90 px-4 py-3 text-xs flex flex-wrap items-center justify-between gap-3">
                <div className="space-y-0.5">
                  <div className="text-zinc-300 font-medium">
                    Peak storage: <span className="text-white">{formatBytes(preflight.estimate.peak_staging_bytes) || "Unknown"}</span>{" "}
                    <span className="text-zinc-500">({confidenceLabel(preflight.estimate.confidence)})</span>
                  </div>
                  <div className="text-[11px] text-zinc-400">
                    Usable: {formatBytes(preflight.staging_volume.usable_bytes) || "0 B"} · Sibling active:{" "}
                    {formatBytes(preflight.staging_volume.other_reserved_bytes) || "0 B"}
                  </div>
                </div>
                <span
                  className={`px-2.5 py-1 rounded-full text-[11px] font-medium border ${
                    preflight.ready
                      ? "text-emerald-300 bg-emerald-500/10 border-emerald-500/30"
                      : "text-rose-300 bg-rose-500/10 border-rose-500/30"
                  }`}
                >
                  {preflight.ready ? "Storage Ready" : "Insufficient Space"}
                </span>
              </div>
            )}

            {!result && (
              <section className="recent-panel">
                <div className="recent-heading">
                  <h2>Recent downloads</h2>
                  <button onClick={() => setTab("history")}>
                    View history <ArrowUpRight size={14} />
                  </button>
                </div>
                {history.length ? (
                  <ul>
                    {history.slice(0, 3).map((h) => (
                      <li key={h.id}>
                        <Disc3 size={19} />
                        <span>{h.title}</span>
                        <small>
                          {sourceLabel(h.source)} · {h.format}
                        </small>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p>
                    <Disc3 size={19} /> Completed downloads will appear here.
                  </p>
                )}
              </section>
            )}

            {/* VIDEO RESULT */}
            {result?.kind === "video" && (
              <div className="studio-panel p-4 sm:p-5 space-y-4">
                <div className="flex flex-col sm:flex-row gap-4">
                  {result.thumbnail && (
                    <img
                      src={result.thumbnail}
                      alt={result.title}
                      className="w-full sm:w-48 h-28 object-cover rounded-xl border border-white/10 shrink-0"
                    />
                  )}
                  <div className="flex-1 min-w-0 space-y-1.5">
                    <span className="inline-block text-[11px] font-medium px-2.5 py-0.5 rounded-full bg-lilac-500/15 text-lilac-300 border border-lilac-500/30">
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
                        ? "bg-lilac-600 text-white"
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
                        ? "bg-lilac-600 text-white"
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
                            estimated_media_bytes: vf.approx_size_bytes ?? null,
                            size_confidence: vf.approx_size_bytes ? "estimated" : "unknown",
                          })
                        }
                        className="flex flex-col items-start p-3 rounded-xl border border-white/10 bg-zinc-950 hover:border-lilac-500 hover:bg-zinc-900 transition text-left cursor-pointer"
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
                            estimated_media_bytes: af.approx_size_bytes ?? null,
                            size_confidence: af.approx_size_bytes ? "estimated" : "unknown",
                          })
                        }
                        className="flex flex-col items-start p-3 rounded-xl border border-white/10 bg-zinc-950 hover:border-lilac-500 hover:bg-zinc-900 transition text-left cursor-pointer"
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
                key={result.id}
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
            {result?.kind === "social" && (() => {
              const knownBytes = result.items.reduce(
                (acc, it) => acc + (it.estimated_bytes ?? 0),
                0
              );
              const allKnown =
                result.items.length > 0 &&
                result.items.every((it) => typeof it.estimated_bytes === "number" && it.estimated_bytes > 0);
              const destFolderLabel =
                delivery === "send_to_device"
                  ? "Device delivery (browser / ZIP)"
                  : `${settings?.output_dir || "Downloads/ProDownloader"}${
                      settings?.organize_by_platform
                        ? `/${
                            result.source === "instagram"
                              ? "Instagram"
                              : result.source === "reddit"
                                ? "Reddit"
                                : "X"
                          }`
                        : ""
                    }`;
              return (
              <div className="studio-panel p-4 sm:p-5 space-y-4">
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
                    <p className="text-xs text-zinc-400">
                      {result.author ? `@${result.author}` : "Public"} · Quality: Best available source
                    </p>
                  </div>
                </div>

                <div className="grid grid-cols-1 sm:grid-cols-4 gap-2 text-xs">
                  <div className="px-3 py-2 rounded-lg bg-zinc-950 border border-white/10">
                    <div className="text-zinc-500 text-[10px] uppercase">Media Items</div>
                    <div className="text-zinc-200 font-medium mt-0.5">
                      {result.items.map((it) => `#${it.index} ${it.kind === "gif" ? "MP4 ANIM" : it.kind.toUpperCase()}`).join(" · ")}
                    </div>
                  </div>
                  <div className="px-3 py-2 rounded-lg bg-zinc-950 border border-white/10">
                    <div className="text-zinc-500 text-[10px] uppercase">Authentication</div>
                    <div className="text-zinc-200 font-medium mt-0.5">
                      {result.authentication || "Not required"}
                    </div>
                  </div>
                  <div className="px-3 py-2 rounded-lg bg-zinc-950 border border-white/10">
                    <div className="text-zinc-500 text-[10px] uppercase">Estimated Size</div>
                    <div className="text-zinc-200 font-medium mt-0.5">
                      {knownBytes > 0
                        ? `~${formatBytes(knownBytes)}${allKnown ? "" : "+"}`
                        : "Unknown until download"}
                    </div>
                  </div>
                  <div className="px-3 py-2 rounded-lg bg-zinc-950 border border-white/10 min-w-0">
                    <div className="text-zinc-500 text-[10px] uppercase">Destination</div>
                    <div className="text-zinc-200 font-medium mt-0.5 truncate" title={destFolderLabel}>
                      {destFolderLabel}
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2.5">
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
                        estimated_media_bytes: knownBytes > 0 ? knownBytes : null,
                        size_confidence: allKnown ? "estimated" : "unknown",
                      })
                    }
                    className="inline-flex items-center gap-2 px-4 py-2 rounded-xl bg-lilac-600 hover:bg-lilac-500 text-sm font-medium text-white transition cursor-pointer"
                  >
                    <Download className="w-4 h-4" />
                    Download now
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setResult(null);
                      setPreflight(null);
                    }}
                    className="inline-flex items-center gap-2 px-3.5 py-2 rounded-xl border border-white/10 hover:bg-white/5 text-sm text-zinc-300 transition cursor-pointer"
                  >
                    Cancel
                  </button>
                </div>
              </div>
              );
            })()}

          </div>
        )}

        {tab !== "download" && <h1 className="workspace-title">{{queue: "Download queue", history: "History", settings: "Settings"}[tab]}</h1>}

        {/* QUEUE TAB */}
        {tab === "queue" && (
          <QueuePanel
            jobs={jobs}
            onCancel={(id) => {
              cancelJob(id).catch(() => {});
            }}
            onRetry={(id) => {
              retryJob(id)
                .then((nextJob) => {
                  setJobs((prev) => [nextJob, ...prev.filter((j) => j.id !== nextJob.id)]);
                })
                .catch(() => {});
            }}
          />
        )}

        {/* HISTORY TAB */}
        {tab === "history" && (
          <div className="studio-panel p-4 space-y-3">
            <div className="flex items-center justify-between">
              <h2 className="text-sm font-semibold text-white">
                {history.length} completed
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
            health={health}
            updateInfo={updateInfo}
            onCheckUpdate={async () => {
              await refreshUpdateStatus(true);
            }}
            onSave={async (updated) => {
              const saved = await saveSettings(updated);
              setSettings(saved);
            }}
          />
        )}
      </div>
    </main>
  );
}
