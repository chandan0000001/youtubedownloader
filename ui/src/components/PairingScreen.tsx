import React from "react";
import { Lock } from "lucide-react";

interface PairingScreenProps {
  pairingCodeInput: string;
  onChangeCode: (value: string) => void;
  pairingError: string;
  pairingBusy: boolean;
  onSubmit: (e: React.FormEvent) => void;
}

export function PairingScreen({
  pairingCodeInput,
  onChangeCode,
  pairingError,
  pairingBusy,
  onSubmit,
}: PairingScreenProps) {
  return (
    <div className="min-h-screen flex items-center justify-center p-4">
      <form
        onSubmit={onSubmit}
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
          onChange={(e) => onChangeCode(e.target.value.toUpperCase())}
          aria-label="Pairing code"
          placeholder="8-character pairing code"
          autoFocus
          className="w-full px-3.5 py-2.5 rounded-xl bg-zinc-950 border border-white/15 font-mono tracking-widest text-white focus:outline-none focus:border-lilac-500"
        />
        {pairingError && <p className="text-xs text-rose-400">{pairingError}</p>}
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
