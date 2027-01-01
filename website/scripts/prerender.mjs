import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { resolveSiteOrigin } from "./site-config.mjs";
import { paths } from "./generate-meta.mjs";
import { renderPage, markdownGuides } from "../.prerender/prerender.js";
const escape = (value) =>
  value
    .replaceAll("&", "&amp;")
    .replaceAll('"', "&quot;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;");
const ogImageForPath = (path) => {
  if (path === "/") return "/social-card.png";
  if (path === "/download") return "/og/download.png";
  if (path === "/download/linux") return "/og/download-linux.png";
  if (path === "/download/windows") return "/og/download-windows.png";
  if (path === "/download/macos") return "/og/download-macos.png";
  if (path === "/docs" || path.startsWith("/docs/")) return "/og/docs.png";
  if (path === "/changelog") return "/og/changelog.png";
  if (path === "/security") return "/og/security.png";
  if (path === "/support") return "/og/support.png";
  if (path === "/contact") return "/og/contact.png";
  if (path === "/showcase") return "/og/showcase.png";
  if (path === "/privacy" || path === "/terms") return "/og/legal.png";
  return "/social-card.png";
};

const origin = resolveSiteOrigin();
const template = readFileSync("dist/index.html", "utf8");
for (const path of paths) {
  const page = await renderPage(path);
  const title = page.title + " — ProTube";
  const ogImagePath = ogImageForPath(path);
  let html = template.replace(
    /<title>[\s\S]*?<\/title>/,
    `<title>${escape(title)}</title>`,
  );
  for (const key of ["description", "og:description", "twitter:description"]) {
    html = html.replace(
      new RegExp(
        `(<meta[^>]+(?:name|property)="${key}"[^>]+content=")[^"]*(")`,
      ),
      `$1${escape(page.description)}$2`,
    );
  }
  for (const key of ["og:title", "twitter:title"])
    html = html.replace(
      new RegExp(
        `(<meta[^>]+(?:name|property)="${key}"[^>]+content=")[^"]*(")`,
      ),
      `$1${escape(title)}$2`,
    );
  html = html.replace(
    /<div id="root"><\/div>/,
    `<div id="root">${page.body}</div>`,
  );
  if (origin) {
    const url = new URL(path, origin).href;
    html = html.replace(
      /(<meta[^>]+property="og:url"[^>]+content=")[^"]*(")/,
      `$1${escape(url)}$2`,
    );
    html = html.replaceAll(
      'content="/social-card.png"',
      `content="${origin}${ogImagePath}"`,
    );
    const structured = {
      "@context": "https://schema.org",
      "@type": "WebPage",
      name: title,
      description: page.description,
      url,
      isPartOf: { "@type": "WebSite", name: "ProTube", url: origin + "/" },
      inLanguage: "en",
    };
    html = html.replace(
      "</head>",
      `<link rel="canonical" href="${escape(url)}" />\n<script type="application/ld+json">${JSON.stringify(structured).replaceAll("<", "\\u003c")}</script>\n</head>`,
    );
  }
  if (path.startsWith("/docs/"))
    html = html.replace(
      "</head>",
      `<link rel="alternate" type="text/markdown" href="${path}.md" />\n</head>`,
    );
  if (page.noindex)
    html = html.replace('content="index,follow"', 'content="noindex,nofollow"');
  const output =
    path === "/"
      ? "dist/index.html"
      : join("dist", path.slice(1), "index.html");
  mkdirSync(dirname(output), { recursive: true });
  writeFileSync(output, html);
}
for (const { slug, text } of markdownGuides())
  writeFileSync(join("dist", "docs", slug + ".md"), text);
console.log(
  `Prerendered ${paths.length} routes and ${markdownGuides().length} Markdown guides; ${origin ? "production indexing enabled" : "preview remains noindex"}.`,
);
