import { useState } from "react";
import { Command } from "./Command";
export function IntegrityGuide() {
  const [os, setOS] = useState("Linux");
  return (
    <section className="integrity-guide">
      <h3>Checking a direct download?</h3>
      <p>
        The installer performs checksum, manifest and build-identity checks for
        you. For a direct binary, download the executable, SHA256SUMS.txt and
        release-manifest.json from the same versioned release first.
      </p>
      <div
        className="segmented"
        role="group"
        aria-label="Checksum verification platform"
      >
        {["Linux", "Windows"].map((label) => (
          <button
            key={label}
            aria-pressed={os === label}
            onClick={() => setOS(label)}
          >
            {label}
          </button>
        ))}
      </div>
      <Command
        code={
          os === "Linux"
            ? "sha256sum --ignore-missing -c SHA256SUMS.txt"
            : "Get-FileHash .\\protube-windows-x86_64.exe -Algorithm SHA256\nGet-Content .\\SHA256SUMS.txt"
        }
        shell={os === "Linux" ? "bash" : "PowerShell"}
        expected={
          os === "Linux"
            ? "The downloaded binary is reported as OK. Stop if verification fails."
            : "Compare the complete SHA-256 value with the matching executable entry in SHA256SUMS.txt before running it."
        }
      />
      <p>
        These commands check file integrity, not an independent publisher
        signature. A manual checksum alone does not check embedded version or
        commit identity. Use the recommended installer for the complete
        verification workflow.
      </p>
    </section>
  );
}
