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
        ]}
      />
      <p className="requirement-footnote">
        Deno and local EJS are feature-specific to full YouTube support. The
        setup assistant checks all five for a complete environment. Node.js is
        not a substitute for this Deno/EJS check.
      </p>
    </div>
  );
}
