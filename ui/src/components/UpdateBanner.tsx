import { Sparkles, Terminal, X } from "lucide-react";
import { UpdateCheckInfo } from "../types";

interface UpdateBannerProps {
  updateInfo: UpdateCheckInfo;
  updateBusy: boolean;
  updateSuccessMsg: string;
  updateErrMsg: string;
  showManualUpdate: boolean;
  onToggleManual: () => void;
  onApplyUpdate: () => void;
  onDismissUpdate: () => void;
}

export function UpdateBanner({
  updateInfo,
  updateBusy,
  updateSuccessMsg,
  updateErrMsg,
  showManualUpdate,
  onToggleManual,
  onApplyUpdate,
  onDismissUpdate,
}: UpdateBannerProps) {
  return (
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
          onClick={onDismissUpdate}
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
      {updateErrMsg && <p className="text-rose-400">{updateErrMsg}</p>}

      <div className="flex flex-wrap items-center gap-2 pt-0.5">
        {updateInfo.can_self_update ? (
          <button
            type="button"
            disabled={updateBusy}
            onClick={onApplyUpdate}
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
          onClick={onDismissUpdate}
          className="px-3 py-1.5 rounded-lg border border-white/10 bg-zinc-900 hover:bg-zinc-800 text-zinc-300 transition cursor-pointer"
        >
          Skip / Remind later
        </button>
        <button
          type="button"
          onClick={onToggleManual}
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
  );
}
