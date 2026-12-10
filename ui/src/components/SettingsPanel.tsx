import { useState } from "react";
import { Save } from "lucide-react";
import type { AppSettings } from "../types";

interface Props {
  settings: AppSettings;
  onSave: (s: AppSettings) => Promise<void>;
}

export function SettingsPanel({ settings, onSave }: Props) {
  const [form, setForm] = useState<AppSettings>(settings);
  const [saving, setSaving] = useState(false);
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
      className="rounded-2xl border border-white/10 bg-black/80 backdrop-blur-md p-5 space-y-5"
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
            className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100 focus:outline-none focus:border-cyan-500"
          />
        </div>

        <label className="inline-flex items-center gap-2 text-sm text-zinc-300 cursor-pointer">
          <input
            type="checkbox"
            checked={form.organize_by_platform}
            onChange={(e) =>
              setForm({ ...form, organize_by_platform: e.target.checked })
            }
            className="rounded border-white/20 bg-zinc-950 text-cyan-500"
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
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100 focus:outline-none focus:border-cyan-500"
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
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100 focus:outline-none focus:border-cyan-500"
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
              className="w-full px-3 py-2 text-sm rounded-xl bg-zinc-950 border border-white/10 text-zinc-100 focus:outline-none focus:border-cyan-500"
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

        <label className="inline-flex items-center gap-2 text-sm text-zinc-300 cursor-pointer">
          <input
            type="checkbox"
            checked={form.embed_thumbnail}
            onChange={(e) => setForm({ ...form, embed_thumbnail: e.target.checked })}
            className="rounded border-white/20 bg-zinc-950 text-cyan-500"
          />
          Embed cover art thumbnail in MP3/M4A files
        </label>
      </div>

      <div className="flex items-center justify-between pt-2 border-t border-white/10">
        <span className={`text-xs ${saveError ? "text-rose-400" : "text-emerald-400"}`}>
          {saveError || savedMsg}
        </span>
        <button
          type="submit"
          disabled={saving}
          className="inline-flex items-center gap-1.5 px-4 py-2 text-sm font-medium rounded-xl bg-cyan-600 hover:bg-cyan-500 text-white transition cursor-pointer"
        >
          <Save className="w-4 h-4" />
          {saving ? "Saving..." : "Save Settings"}
        </button>
      </div>
    </form>
  );
}
