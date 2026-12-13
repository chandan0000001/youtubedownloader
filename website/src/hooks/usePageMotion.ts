import { useEffect, type RefObject } from "react";
/** Scoped route choreography, matching GSAP's React and reduced-motion guidance. */
export function usePageMotion(
  root: RefObject<HTMLElement | null>,
  route: string,
) {
  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | undefined;
    void import("gsap")
      .then(({ gsap }) => {
        if (disposed || !root.current) return;
        const element = root.current;
        const media = gsap.matchMedia();
        media.add("(prefers-reduced-motion: no-preference)", () => {
          const ctx = gsap.context(() => {
            const timeline = gsap.timeline({
              defaults: {
                duration: 0.55,
                ease: "power3.out",
                clearProps: "all",
              },
            });
            const titles = element.querySelectorAll("[data-page-title]");
            const art = element.querySelectorAll("[data-page-art]");
            if (titles.length)
              timeline.from(titles, {
                y: 18,
                opacity: 0,
              });
            if (art.length) timeline.from(art, { y: 16, opacity: 0 }, 0.1);
          }, element);
          return () => ctx.revert();
        });
        cleanup = () => media.revert();
      })
      .catch(() => {
        /* Reading and navigation never depend on motion. */
      });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [root, route]);
}
