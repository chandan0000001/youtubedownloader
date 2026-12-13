import { useEffect, type RefObject } from "react";

/** Optional scoped motion, with a complete static fallback. */
export function useProductMotion(root: RefObject<HTMLDivElement | null>) {
  useEffect(() => {
    let disposed = false;
    let cleanup: (() => void) | undefined;
    void import("gsap")
      .then(({ gsap }) => {
        if (disposed || !root.current) return;
        const container = root.current;
        const media = gsap.matchMedia();
        media.add("(prefers-reduced-motion: no-preference)", () => {
          const context = gsap.context(() => {
            const intro = gsap.timeline({
              defaults: { ease: "power3.out", duration: 0.7 },
            });
            intro
              .from(".home-intro-heading h1", {
                y: 24,
                opacity: 0,
                clearProps: "all",
              })
              .from(
                ".home-intro-heading h1 > span",
                { clipPath: "inset(0 100% 0 0)", clearProps: "all" },
                0.16,
              )
              .from(
                ".local-workspace",
                {
                  y: 28,
                  rotation: 0,
                  opacity: 0,
                  transformOrigin: "50% 100%",
                  clearProps: "all",
                },
                0.12,
              );
          }, container);
          const observer = new IntersectionObserver(
            (entries) => {
              for (const entry of entries) {
                if (!entry.isIntersecting) continue;
                context.add(() => {
                  gsap.from(entry.target.querySelectorAll(".lifecycle-row"), {
                    x: 20,
                    opacity: 0,
                    stagger: 0.08,
                    duration: 0.55,
                    ease: "power3.out",
                    clearProps: "all",
                  });
                });
                observer.unobserve(entry.target);
              }
            },
            { threshold: 0.15 },
          );
          container
            .querySelectorAll(".lifecycle-ledger")
            .forEach((element) => observer.observe(element));
          return () => {
            observer.disconnect();
            context.revert();
          };
        });
        cleanup = () => media.revert();
      })
      .catch(() => {
        /* The product page remains usable without GSAP. */
      });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [root]);
}
