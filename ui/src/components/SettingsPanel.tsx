import { displayPath } from "../utils/format";
import { useEffect, useState } from "react";
import { Lock, RefreshCw, Save, ShieldCheck, Trash2, Upload } from "lucide-react";
import {
  clearInstagramAuth,
  getDependencies,
  getDiagnostics,
  getInstagramAuth,
  recheckDependencies,
  setInstagramAuth,
} from "../api/transport";
import type {
  AppSettings,
  DependencyReport,
  DiagnosticsInfo,
  HealthInfo,
  InstagramAuthStatus,
  IsolationMode,
  UpdateCheckInfo,
} from "../types";
import { formatBytes } from "../utils/format";

interface Props {
  settings: AppSettings;
  health?: HealthInfo | null;
  updateInfo?: UpdateCheckInfo | null;
  onCheckUpdate?: () => Promise<void>;
  onSave: (s: AppSettings) => Promise<void>;
}

export function SettingsPanel({
  settings,
  health,
  updateInfo,
  onCheckUpdate,
  onSave,
}: Props) {
  const [form, setForm] = useState<AppSettings>({
    ...settings,
    banner_theme: settings.banner_theme || "rgb_fade",
    temp_max_gb: settings.temp_max_gb ?? 4,
    min_free_reserve_mb: settings.min_free_reserve_mb ?? 256,
    unknown_size_default_mb: settings.unknown_size_default_mb ?? 256,
    isolation_mode: settings.isolation_mode || "auto",
    staging_on_dest_volume: settings.staging_on_dest_volume ?? true,
  });
  const [diag, setDiag] = useState<DiagnosticsInfo | null>(null);
  const [depReport, setDepReport] = useState<DependencyReport | null>(null);
  const [igAuth, setIgAuth] = useState<InstagramAuthStatus | null>(null);
  const [igAuthBusy, setIgAuthBusy] = useState(false);
  const [igAuthMsg, setIgAuthMsg] = useState("");
  const [igAuthErr, setIgAuthErr] = useState("");
  const [recheckingDeps, setRecheckingDeps] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    getDiagnostics()
      .then(setDiag)
      .catch(() => {});
    getDependencies()
      .then(setDepReport)
      .catch(() => {});
    getInstagramAuth()
      .then(setIgAuth)
      .catch(() => {});
  }, []);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [savedMsg, setSavedMsg] = useState("");
  const [saveError, setSaveError] = useState("");

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    setSavedMsg("");
    setSaveError("");
    try {
      await onSave(form);
      setSavedMsg("Settings saved.");
    } catch (err) {
      setSaveError(err instanceof Error ? err.message : "Could not save settings.");
    } finally {
      setSaving(false);
    }
  };

  return (
    <form
      onSubmit={handleSubmit}
      className="studio-panel p-5 space-y-5"
    >
      <div>
        <h2 className="text-base font-semibold text-white">Download Preferences</h2>
        <p className="text-xs text-zinc-400 mt-0.5">
          Stored locally in SQLite and shared between terminal and browser/mobile modes.
        </p>
      </div>

      <div className="space-y-4">
        <div>
          <label className="block text-xs font-medium text-zinc-300 mb-1.5">
            Default Save Root (Laptop)
          </label>
          <input
            type="text"
            value={displayPath(form.output_dir)}
            onChange={(e) => setForm({ ...form, output_dir: e.target.value })}
            placeholder="~/Downloads/ProDownloader"
            className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100 focus:outline-none focus:border-lilac-500"
          />
        </div>

        <label className="inline-flex items-center gap-2 text-sm text-zinc-300 cursor-pointer">
          <input
            type="checkbox"
            checked={form.organize_by_platform}
            onChange={(e) =>
              setForm({ ...form, organize_by_platform: e.target.checked })
            }
            className="rounded border-white/20 bg-zinc-950 text-lilac-500"
          />
          Organize into platform folders (YouTube / Music / Instagram / X)
        </label>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <div>
            <label className="block text-xs font-medium text-zinc-300 mb-1.5">
              Cookies Source (for private/age-gated links)
            </label>
            <select
              value={form.cookie_source}
              onChange={(e) => setForm({ ...form, cookie_source: e.target.value })}
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100 focus:outline-none focus:border-lilac-500"
            >
              <option value="none">None</option>
              <option value="chrome">Chrome Browser</option>
              <option value="brave">Brave Browser</option>
              <option value="firefox">Firefox Browser</option>
              <option value="chromium">Chromium Browser</option>
              <option value="file">Custom cookies.txt File</option>
            </select>
          </div>

          <div>
            <label className="block text-xs font-medium text-zinc-300 mb-1.5">
              Max Concurrent Downloads
            </label>
            <input
              type="number"
              min={1}
              max={6}
              value={form.max_concurrent_jobs}
              onChange={(e) =>
                setForm({
                  ...form,
                  max_concurrent_jobs: Math.max(1, Math.min(6, Number(e.target.value) || 1)),
                })
              }
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100 focus:outline-none focus:border-lilac-500"
            />
          </div>
        </div>

        {form.cookie_source === "file" && (
          <div>
            <label className="block text-xs font-medium text-zinc-300 mb-1.5">
              cookies.txt Path
            </label>
            <input
              type="text"
              value={displayPath(form.cookie_file_path)}
              onChange={(e) => setForm({ ...form, cookie_file_path: e.target.value })}
              placeholder="/home/chandan/cookies.txt"
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100 focus:outline-none focus:border-lilac-500"
            />
          </div>
        )}

        <div className="grid grid-cols-1 sm:grid-cols-3 gap-4">
          <div>
            <label className="block text-xs font-medium text-zinc-300 mb-1.5">
              Default Video Quality
            </label>
            <select
              value={form.default_video_quality}
              onChange={(e) => setForm({ ...form, default_video_quality: e.target.value })}
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100"
            >
              {["2160p", "1440p", "1080p", "720p", "480p", "360p"].map((q) => (
                <option key={q} value={q}>
                  {q}
                </option>
              ))}
            </select>
          </div>
          <div>
            <label className="block text-xs font-medium text-zinc-300 mb-1.5">
              Default Audio Format
            </label>
            <select
              value={form.default_audio_format}
              onChange={(e) => setForm({ ...form, default_audio_format: e.target.value })}
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100"
            >
              <option value="mp3">MP3</option>
              <option value="m4a">M4A</option>
              <option value="wav">WAV</option>
            </select>
          </div>
          <div>
            <label className="block text-xs font-medium text-zinc-300 mb-1.5">
              Default Audio Bitrate
            </label>
            <select
              value={form.default_audio_bitrate}
              onChange={(e) => setForm({ ...form, default_audio_bitrate: e.target.value })}
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100"
            >
              <option value="320">320 kbps</option>
              <option value="192">192 kbps</option>
              <option value="128">128 kbps</option>
            </select>
          </div>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 items-center">
          <label className="inline-flex items-center gap-2 text-sm text-zinc-300 cursor-pointer">
            <input
              type="checkbox"
              checked={form.embed_thumbnail}
              onChange={(e) => setForm({ ...form, embed_thumbnail: e.target.checked })}
              className="rounded border-white/20 bg-zinc-950 text-lilac-500"
            />
            Embed cover art thumbnail in MP3/M4A files
          </label>

          <div>
            <label className="block text-xs font-medium text-zinc-300 mb-1.5">
              Terminal Banner Appearance
            </label>
            <select
              value={form.banner_theme || "rgb_fade"}
              onChange={(e) => setForm({ ...form, banner_theme: e.target.value })}
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100"
            >
              <option value="rgb_fade">RGB Fade (Default)</option>
              <option value="aurora">Aurora</option>
              <option value="classic_purple">Classic Purple</option>
              <option value="monochrome">Monochrome (Plain)</option>
            </select>
          </div>
        </div>

        <div className="pt-3 border-t border-white/10 space-y-3">
          <div className="flex items-center justify-between">
            <h3 className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
              Storage Safety &amp; Subprocess Sandbox
            </h3>
            {diag && (
              <span className="inline-flex items-center gap-1 text-[11px] px-2 py-0.5 rounded-full border border-emerald-500/30 bg-emerald-500/10 text-emerald-300">
                <ShieldCheck className="w-3 h-3" />
                {diag.sandbox.hard_os_net_isolation_for_downloads}
                {diag.sandbox.landlock_abi ? ` · Landlock v${diag.sandbox.landlock_abi}` : ""}
              </span>
            )}
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
            <div>
              <label className="block text-xs font-medium text-zinc-300 mb-1">
                Free Disk Reserve (MB)
              </label>
              <input
                type="number"
                min={64}
                max={102400}
                value={form.min_free_reserve_mb ?? 256}
                onChange={(e) =>
                  setForm({
                    ...form,
                    min_free_reserve_mb: Number(e.target.value) || 256,
                  })
                }
                className="w-full px-3 py-1.5 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100"
              />
            </div>

            <div>
              <label className="block text-xs font-medium text-zinc-300 mb-1">
                Device Temp Cap (GB)
              </label>
              <input
                type="number"
                min={1}
                max={512}
                value={form.temp_max_gb ?? 4}
                onChange={(e) =>
                  setForm({
                    ...form,
                    temp_max_gb: Number(e.target.value) || 4,
                  })
                }
                className="w-full px-3 py-1.5 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100"
              />
            </div>

            <div>
              <label className="block text-xs font-medium text-zinc-300 mb-1">
                Sandbox Policy
              </label>
              <select
                value={form.isolation_mode || "auto"}
                onChange={(e) =>
                  setForm({
                    ...form,
                    isolation_mode: e.target.value as IsolationMode,
                  })
                }
                className="w-full px-3 py-1.5 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100"
              >
                <option value="auto">Auto (OS Sandbox)</option>
                <option value="strict">Strict (Fail Closed)</option>
                <option value="best_effort">Best Effort (Proxy)</option>
              </select>
            </div>
          </div>

          <label className="inline-flex items-center gap-2 text-xs text-zinc-300 cursor-pointer">
            <input
              type="checkbox"
              checked={form.staging_on_dest_volume ?? true}
              onChange={(e) =>
                setForm({ ...form, staging_on_dest_volume: e.target.checked })
              }
              className="rounded border-white/20 bg-zinc-950 text-lilac-500"
            />
            Stage active downloads on destination volume (atomic same-FS publish)
          </label>

          {diag && (
            <p className="text-[11px] text-zinc-500">
              Quota mode: {diag.quota.enforcement_mode} ({diag.quota.fs_type}) · Active cross-process reservations: {diag.active_reservations.length} (temp cap {formatBytes(diag.temp_quota_max_bytes) || `${form.temp_max_gb} GB`})
            </p>
          )}
        </div>

        <div className="pt-3 border-t border-white/10 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
                Instagram Authentication (Isolated Session)
              </h3>
              <p className="text-[11px] text-zinc-500 mt-0.5">
                Used only when Instagram requires login; separate from YouTube/X cookies and never logged or exposed.
              </p>
            </div>
            <span
              className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[11px] border ${
                igAuth?.configured
                  ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
                  : "border-white/10 bg-zinc-900 text-zinc-400"
              }`}
            >
              {igAuth?.configured
                ? `Active (${igAuth.source}${igAuth.cookie_count ? ` · ${igAuth.cookie_count} cookies` : ""})`
                : "Public mode (no cookies)"}
            </span>
          </div>

          {igAuth?.lan_restricted ? (
            <p className="inline-flex items-center gap-1.5 text-[11px] text-amber-300/90">
              <Lock className="w-3.5 h-3.5 shrink-0" />
              Cookie changes are disabled from remote LAN clients; configure Instagram Auth on the host device.
            </p>
          ) : (
            <div className="flex flex-wrap items-center gap-2">
              <select
                value={igAuth?.source && igAuth.source !== "file" ? igAuth.source : "none"}
                disabled={igAuthBusy}
                onChange={(e) => {
                  const source = e.target.value;
                  setIgAuthBusy(true);
                  setIgAuthMsg("");
                  setIgAuthErr("");
                  setInstagramAuth({ source })
                    .then((st) => {
                      setIgAuth(st);
                      setIgAuthMsg(
                        source === "none"
                          ? "Instagram session cleared."
                          : `Instagram browser cookies set to ${source}.`
                      );
                    })
                    .catch((err) => {
                      setIgAuthErr(err instanceof Error ? err.message : String(err));
                    })
                    .finally(() => setIgAuthBusy(false));
                }}
                className="px-3 py-1.5 text-xs rounded-xl bg-zinc-950 border border-white/10 text-zinc-100"
              >
                <option value="none">No browser session</option>
                <option value="chrome">Chrome (Instagram)</option>
                <option value="brave">Brave (Instagram)</option>
                <option value="firefox">Firefox (Instagram)</option>
                <option value="chromium">Chromium (Instagram)</option>
              </select>

              <label className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-xl border border-white/10 bg-zinc-900 hover:bg-zinc-800 text-zinc-200 transition cursor-pointer">
                <Upload className="w-3.5 h-3.5" />
                Import Netscape cookies.txt
                <input
                  type="file"
                  accept=".txt"
                  disabled={igAuthBusy}
                  className="hidden"
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    e.target.value = "";
                    if (!file) return;
                    setIgAuthBusy(true);
                    setIgAuthMsg("");
                    setIgAuthErr("");
                    file
                      .text()
                      .then((cookie_content) =>
                        setInstagramAuth({ source: "file", cookie_content })
                      )
                      .then((st) => {
                        setIgAuth(st);
                        setIgAuthMsg(
                          `Verified ${st.cookie_count ?? "active"} Instagram cookies and stored privately.`
                        );
                      })
                      .catch((err) => {
                        setIgAuthErr(err instanceof Error ? err.message : String(err));
                      })
                      .finally(() => setIgAuthBusy(false));
                  }}
                />
              </label>

              {igAuth?.configured && (
                <button
                  type="button"
                  disabled={igAuthBusy}
                  onClick={() => {
                    setIgAuthBusy(true);
                    setIgAuthMsg("");
                    setIgAuthErr("");
                    clearInstagramAuth()
                      .then((st) => {
                        setIgAuth(st);
                        setIgAuthMsg("Removed Instagram session.");
                      })
                      .catch((err) => {
                        setIgAuthErr(err instanceof Error ? err.message : String(err));
                      })
                      .finally(() => setIgAuthBusy(false));
                  }}
                  className="inline-flex items-center gap-1 px-2.5 py-1.5 text-xs rounded-xl border border-rose-500/30 bg-rose-500/10 hover:bg-rose-500/20 text-rose-300 transition cursor-pointer disabled:opacity-50"
                >
                  <Trash2 className="w-3.5 h-3.5" /> Remove Session
                </button>
              )}
            </div>
          )}
          {igAuthMsg && <p className="text-[11px] text-emerald-300">{igAuthMsg}</p>}
          {igAuthErr && <p className="text-[11px] text-rose-400">{igAuthErr}</p>}
        </div>

        <div className="pt-3 border-t border-white/10 space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
                Dependency Manager
              </h3>
              {depReport && (
                <p className="text-[11px] text-zinc-500 mt-0.5">
                  {depReport.platform.distro_pretty || depReport.platform.os} ({depReport.platform.arch})
                  {depReport.platform.package_manager
                    ? ` · ${depReport.platform.package_manager}`
                    : ""}
                </p>
              )}
            </div>
            <button
              type="button"
              disabled={recheckingDeps}
              onClick={() => {
                setRecheckingDeps(true);
                recheckDependencies()
                  .then(setDepReport)
                  .catch(() => {})
                  .finally(() => setRecheckingDeps(false));
              }}
              className="inline-flex items-center gap-1.5 px-2.5 py-1 text-xs font-medium rounded-xl border border-white/10 bg-zinc-900 hover:bg-zinc-800 text-zinc-200 transition cursor-pointer disabled:opacity-50"
            >
              <RefreshCw className={`w-3 h-3 ${recheckingDeps ? "animate-spin" : ""}`} />
              {recheckingDeps ? "Rechecking..." : "Recheck Dependencies"}
            </button>
          </div>

          {depReport && (
            <div className="space-y-1.5">
              {depReport.dependencies.map((d) => (
                <div
                  key={d.name}
                  className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-white/10 bg-zinc-950/70 px-3 py-2 text-xs"
                >
                  <div>
                    <span className="font-medium text-zinc-100">{d.name}</span>
                    <span className="text-zinc-500 ml-2">
                      {d.installed_version ? `v${d.installed_version}` : `min >= ${d.minimum_version}`}
                    </span>
                    {d.executable_path && (
                      <div className="text-[11px] text-zinc-500 font-mono">
                        {displayPath(d.executable_path)}
                      </div>
                    )}
                    {!d.ready && (
                      <div className="text-[11px] text-amber-300/90 mt-0.5">{d.detail}</div>
                    )}
                  </div>
                  <span
                    className={`px-2 py-0.5 rounded-full text-[11px] border ${
                      d.ready
                        ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
                        : "border-amber-500/30 bg-amber-500/10 text-amber-200"
                    }`}
                  >
                    {d.state}
                  </span>
                </div>
              ))}
              {!depReport.all_ready && (
                <div className="rounded-xl border border-amber-500/30 bg-amber-500/10 p-3 text-[11px] text-amber-100 space-y-1">
                  <p className="font-medium">
                    Repair in host terminal with <code className="text-white">protube setup</code> or copy:
                  </p>
                  {depReport.setup_plan.warnings.map((w, i) => (
                    <p key={i} className="text-amber-200/90">! {w}</p>
                  ))}
                  {depReport.setup_plan.manual_steps.map((cmd, i) => (
                    <div key={i} className="font-mono text-zinc-200 bg-black/40 px-2 py-1 rounded">
                      {cmd}
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-white/10">
        <div className="text-xs text-zinc-400">
          <span>
            ProTube{" "}
            <strong className="text-zinc-200">
              v{health?.version || "0.1.6"}
            </strong>
            {health?.git_sha && health.git_sha !== "unknown"
              ? ` (${health.git_sha})`
              : ""}
            {health?.port
              ? ` · Port ${health.port}`
              : typeof window !== "undefined" && window.location.port
                ? ` · Port ${window.location.port}`
                : ""}
          </span>
          {updateInfo?.status_message && !updateInfo.update_available && (
            <span className="ml-2 text-zinc-500">· {updateInfo.status_message}</span>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <a
            href="https://t.me/coder_chandan"
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-xl border border-sky-500/30 bg-sky-500/10 hover:bg-sky-500/20 text-sky-300 transition"
          >
            Contact Developer (@coder_chandan · https://t.me/coder_chandan)
          </a>
          {onCheckUpdate && (
            <button
              type="button"
              disabled={checkingUpdate}
              onClick={() => {
                setCheckingUpdate(true);
                onCheckUpdate().finally(() => setCheckingUpdate(false));
              }}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium rounded-xl border border-white/10 bg-zinc-900 hover:bg-zinc-800 text-zinc-200 transition cursor-pointer disabled:opacity-50"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${checkingUpdate ? "animate-spin" : ""}`} />
              {checkingUpdate ? "Checking..." : "Check for Updates"}
            </button>
          )}
        </div>
      </div>

      <div className="flex items-center justify-between pt-2 border-t border-white/10">
        <span className={`text-xs ${saveError ? "text-rose-400" : "text-emerald-400"}`}>
          {saveError || savedMsg}
        </span>
        <button
          type="submit"
          disabled={saving}
          className="inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium rounded-xl bg-lilac-600 hover:bg-lilac-500 text-white transition cursor-pointer"
        >
          <Save className="w-4 h-4" />
          {saving ? "Saving..." : "Save Settings"}
        </button>
      </div>
    </form>
  );
}
