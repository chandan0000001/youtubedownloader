import { writeFileSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { resolveSiteOrigin } from "./site-config.mjs";
import { pathToFileURL } from "node:url";
export const paths = [
  "/",
  "/download",
  "/showcase",
  "/download/linux",
  "/download/windows",
  "/download/macos",
  "/docs",
  "/docs/installation",
  "/docs/cli",
  "/docs/browser",
  "/docs/lan",
  "/docs/configuration",
  "/docs/troubleshooting",
  "/docs/uninstall",
  "/docs/lifecycle",
  "/docs/instagram",
  "/changelog",
  "/security",
  "/privacy",
  "/terms",
  "/contact",
  "/support",
];
export function generateMetadata(configured, output = "dist") {
  if (!configured) {
    writeFileSync(join(output, "robots.txt"), "User-agent: *\nDisallow: /\n");
    return "Preview build remains noindex. Configure VITE_SITE_URL after owner approval for sitemap/canonical URLs.";
  }
  const url = new URL(configured);
  if (
    url.protocol !== "https:" ||
    url.username ||
    url.password ||
    url.pathname !== "/" ||
    url.search ||
    url.hash
  )
    throw new Error("VITE_SITE_URL must be an HTTPS origin.");
  const origin = url.origin;
  writeFileSync(
    join(output, "robots.txt"),
    `User-agent: *\nAllow: /\nSitemap: ${origin}/sitemap.xml\n`,
  );
  writeFileSync(
    join(output, "sitemap.xml"),
    '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">' +
      paths
        .map((path) => "<url><loc>" + origin + path + "</loc></url>")
        .join("") +
      "</urlset>",
  );
  const html = readFileSync(join(output, "index.html"), "utf8")
    .replace('content="noindex,nofollow"', 'content="index,follow"')
    .replace(
      'content="/social-card.png"',
      'content="' + origin + '/social-card.png"',
    );
  writeFileSync(join(output, "index.html"), html);
  return "Deployment metadata generated for the configured HTTPS origin.";
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  console.log(generateMetadata(resolveSiteOrigin()));
