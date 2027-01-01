import { useEffect, useContext } from "react";
import { useLocation } from "react-router-dom";
import { SeoContext } from "../seo-context";
function ogImageForPath(path: string): string {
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
}

export function Meta({
  title,
  description,
  noindex = false,
}: {
  title: string;
  description: string;
  noindex?: boolean;
}) {
  const collect = useContext(SeoContext);
  const { pathname } = useLocation();
  collect?.({ title, description, noindex });
  useEffect(() => {
    document.title = title + " — ProTube";
    for (const selector of [
      'meta[name="description"]',
      'meta[property="og:description"]',
      'meta[name="twitter:description"]',
    ])
      document.querySelector(selector)?.setAttribute("content", description);
    document
      .querySelector('meta[property="og:title"]')
      ?.setAttribute("content", document.title);
    document
      .querySelector('meta[name="twitter:title"]')
      ?.setAttribute("content", document.title);
    const origin = import.meta.env.VITE_SITE_URL;
    document
      .querySelector('meta[name="robots"]')
      ?.setAttribute(
        "content",
        noindex || !origin ? "noindex,nofollow" : "index,follow",
      );
    if (origin) {
      let link = document.querySelector<HTMLLinkElement>(
        'link[rel="canonical"]',
      );
      if (!link) {
        link = document.createElement("link");
        link.rel = "canonical";
        document.head.append(link);
      }
      link.href = new URL(pathname, origin).href;
      document
        .querySelector('meta[property="og:url"]')
        ?.setAttribute("content", link.href);
      const ogImg = new URL(ogImageForPath(pathname), origin).href;
      document
        .querySelector('meta[property="og:image"]')
        ?.setAttribute("content", ogImg);
      document
        .querySelector('meta[name="twitter:image"]')
        ?.setAttribute("content", ogImg);
    }
  }, [title, description, noindex, pathname]);
  return null;
}
