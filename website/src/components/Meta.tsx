import { useEffect } from "react";
export function Meta({
  title,
  description,
  noindex = false,
}: {
  title: string;
  description: string;
  noindex?: boolean;
}) {
  useEffect(() => {
    document.title = title + " — ProTube";
    for (const selector of [
      'meta[name="description"]',
      'meta[property="og:description"]',
    ])
      document.querySelector(selector)?.setAttribute("content", description);
    document
      .querySelector('meta[property="og:title"]')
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
      link.href = new URL(location.pathname, origin).href;
    }
  }, [title, description, noindex]);
  return null;
}
