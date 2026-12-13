import { useEffect, type RefObject } from "react";

/** Progressive enhancement: content stays readable if motion or loading is unavailable. */
export function useProductMotion(root: RefObject<HTMLDivElement | null>) {
  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    let disposed = false;
    let cleanup: (() => void) | undefined;
    void import("gsap")
      .then(({ gsap }) => {
        if (disposed || !root.current) return;
        const container = root.current;
        const context = gsap.context(() => {
          gsap.from(".hero-copy > h1, .hero-copy > p", {
            y: 22,
            opacity: 0,
            duration: 0.65,
            stagger: 0.075,
            ease: "power3.out",
            clearProps: "all",
          });
          gsap.from(".hero-terminal", {
            y: 32,
              opacity: 0,
            duration: 0.9,
            delay: 0.15,
            ease: "power3.out",
            clearProps: "all",
          });
        }, container);
        const observer = new IntersectionObserver(
          (entries) => {
            for (const entry of entries) {
              if (!entry.isIntersecting) continue;
              context.add(() =>
                gsap.fromTo(
                  entry.target,
                  { y: 26, opacity: 0.45 },
                  {
                    y: 0,
                    opacity: 1,
                    duration: 0.65,
                    ease: "power3.out",
                    clearProps: "all",
                  },
                ),
              );
              observer.unobserve(entry.target);
            }
          },
          { threshold: 0.12 },
        );
        container
          .querySelectorAll(".section-heading, .workflow-step, .feature-row")
          .forEach((el) => observer.observe(el));
        cleanup = () => {
          observer.disconnect();
          context.revert();
        };
      })
      .catch(() => {
        /* Motion is optional; the product page remains fully usable. */
      });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [root]);
}
