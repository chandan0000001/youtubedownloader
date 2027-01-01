import { stableReleaseNotes } from "./release-notes.ts";
import { REPO } from "./config.ts";
export type Asset = {
  name: string;
  size: number;
  browser_download_url: string;
};
export type Release = {
  version: string;
  published_at: string;
  html_url: string;
  body: string;
  assets: Asset[];
};
export const fallback: Release = {
  version: "v0.1.10",
  published_at: "2027-01-01T13:33:00Z",
  html_url: REPO + "/releases/tag/v0.1.10",
  body: stableReleaseNotes,
  assets: [
    ["protube-linux-x86_64", 28762184],
    ["protube-windows-x86_64.exe", 21649408],
    ["release-manifest.json", 3188],
    ["SHA256SUMS.txt", 606],
  ].map(([name, size]) => ({
    name: String(name),
    size: Number(size),
    browser_download_url: REPO + "/releases/download/v0.1.10/" + name,
  })),
};
const names = new Set(fallback.assets.map((a) => a.name));
export function parseRelease(value: unknown): Release {
  if (!value || typeof value !== "object") throw new Error("Invalid release");
  const r = value as Record<string, unknown>;
  if (
    r.draft ||
    r.prerelease ||
    typeof r.tag_name !== "string" ||
    !/^v\d+\.\d+\.\d+$/.test(r.tag_name) ||
    !Array.isArray(r.assets)
  )
    throw new Error("Unsupported release");
  const prefix = REPO + "/releases/download/" + r.tag_name + "/";
  const assets = r.assets.filter(
    (a): a is Asset =>
      !!a &&
      typeof a === "object" &&
      names.has(a.name) &&
      typeof a.size === "number" &&
      a.size > 0 &&
      a.browser_download_url === prefix + a.name,
  );
  if (assets.length !== 4 || new Set(assets.map((a) => a.name)).size !== 4)
    throw new Error("Incomplete release assets");
  const date = typeof r.published_at === "string" ? r.published_at : "";
  if (!Number.isFinite(Date.parse(date)))
    throw new Error("Invalid release date");
  return {
    version: r.tag_name,
    published_at: date,
    html_url: REPO + "/releases/tag/" + r.tag_name,
    body: typeof r.body === "string" ? r.body.slice(0, 12000) : "",
    assets,
  };
}
export async function fetchRelease(signal?: AbortSignal): Promise<Release> {
  const response = await fetch(
    "https://api.github.com/repos/chandan0000001/youtubedownloader/releases?per_page=20",
    {
      signal: signal
        ? AbortSignal.any([signal, AbortSignal.timeout(6000)])
        : AbortSignal.timeout(6000),
      headers: { Accept: "application/vnd.github+json" },
    },
  );
  if (!response.ok) throw new Error("GitHub release lookup unavailable");
  const payload: unknown = await response.json();
  if (!Array.isArray(payload)) throw new Error("Invalid release listing");
  const releases: Release[] = [];
  for (const candidate of payload.slice(0, 20)) {
    try {
      releases.push(parseRelease(candidate));
    } catch {
      /* Rolling, draft and incomplete releases are not download candidates. */
    }
  }
  releases.sort((a, b) =>
    b.version.localeCompare(a.version, "en", { numeric: true }),
  );
  if (!releases.length) throw new Error("No compatible stable release found");
  return releases[0];
}
export function suggestedOS(ua: string): string {
  if (/windows/i.test(ua)) return "windows";
  if (/macintosh|mac os/i.test(ua) && !/iphone|ipad/i.test(ua)) return "macos";
  if (/linux/i.test(ua) && !/android/i.test(ua)) return "linux";
  return "";
}
