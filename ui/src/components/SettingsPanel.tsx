import { useState } from "react";
import { RefreshCw, Save } from "lucide-react";
import type { AppSettings, HealthInfo, UpdateCheckInfo } from "../types";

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
  });
  const [saving, setSaving] = useState(false);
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
            value={form.output_dir}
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
              value={form.cookie_file_path}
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
      </div>

      <div className="flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-white/10">
        <div className="text-xs text-zinc-400">
          <span>
            ProTube{" "}
            <strong className="text-zinc-200">
              v{health?.version || "0.1.1"}
            </strong>
            {health?.git_sha && health.git_sha !== "unknown"
              ? ` (${health.git_sha})`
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
            Contact Developer (@coder_chandan)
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
