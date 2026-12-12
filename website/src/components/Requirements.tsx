import { ResponsiveTable } from "./ResponsiveTable";

export function Requirements() {
  return (
    <div className="requirements-panel">
      <h2>The tools behind ProTube.</h2>
      <p>
        Binary installation and dependency setup are separate. ProTube checks
        real executables and reuses compatible tools already on your host.
      </p>
      <ResponsiveTable
        label="Runtime dependency requirements"
        columns={["Dependency", "Minimum", "Used for"]}
        rows={[
          ["yt-dlp", "2025.11.12", "Media inspection, extraction and download"],
          ["FFmpeg", "4.4", "Merging tracks, audio conversion and artwork"],
          [
            "FFprobe",
            "4.4",
            "Media stream and output verification; usually included with FFmpeg",
          ],
          [
            "Deno",
            "2.3.0",
            "Local JavaScript solving for full YouTube extraction",
          ],
          [
            "Local yt-dlp-ejs",
            "Matching yt-dlp build",
            "YouTube challenge scripts; bundled official builds or compatible local packages",
          ],
          [
            "gallery-dl",
            "1.32.20",
            "Sandboxed Instagram carousel fallback extraction (non-blocking for YouTube and X)",
          ],
        ]}
      />
      <p className="requirement-footnote">
        Deno and local EJS are feature-specific to full YouTube support, while
        gallery-dl (external GPLv2 CLI) is scoped to Instagram fallback and
        never blocks YouTube or X downloads. Node.js is not a substitute for the
        Deno/EJS check.
      </p>
    </div>
  );
}
