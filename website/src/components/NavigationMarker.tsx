import { useEffect, useRef } from "react";
export function NavigationMarker({ route }: { route: string }) {
  const marker = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const element = marker.current;
    const nav = element?.parentElement;
    if (!element || !nav) return;
    let disposed = false;
    let cleanup: (() => void) | undefined;
    void import("gsap")
      .then(({ gsap }) => {
        if (disposed) return;
        const ctx = gsap.context(() => {}, nav);
        const move = () =>
          ctx.add(() => {
            if (disposed) return;
            const active = nav.querySelector<HTMLAnchorElement>(
              'a[aria-current="page"]',
            );
            if (!active) {
              gsap.set(element, { opacity: 0 });
              return;
            }
            const bounds = active.getBoundingClientRect();
            const parent = nav.getBoundingClientRect();
            gsap.to(element, {
              x: bounds.left - parent.left,
              scaleX: bounds.width,
              opacity: 1,
              duration: window.matchMedia("(prefers-reduced-motion: reduce)")
                .matches
                ? 0
                : 0.35,
              ease: "power3.out",
              overwrite: true,
            });
          });
        const observer = new ResizeObserver(move);
        observer.observe(nav);
        move();
        cleanup = () => {
          observer.disconnect();
          ctx.revert();
        };
      })
      .catch(() => {});
    return () => {
      disposed = true;
      cleanup?.();
    };
  }, [route]);
  return <span ref={marker} className="navigation-marker" aria-hidden="true" />;
}
