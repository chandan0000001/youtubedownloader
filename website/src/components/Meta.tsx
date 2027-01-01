import { useEffect, useContext } from "react";
import { useLocation } from "react-router-dom";
import { SeoContext } from "../seo-context";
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
    }
  }, [title, description, noindex, pathname]);
  return null;
}
