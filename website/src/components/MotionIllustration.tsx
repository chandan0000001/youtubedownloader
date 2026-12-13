import {
  Component,
  lazy,
  Suspense,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import {
  ArrowRight,
  Download,
  ShieldCheck,
  TerminalSquare,
  FolderCheck,
} from "lucide-react";
const Composition = lazy(() => import("./DistributionComposition"));
function StaticDiagram({ kind }: { kind: "install" | "security" }) {
  return (
    <div className="motion-static" aria-hidden="true">
      {[Download, ShieldCheck, TerminalSquare, FolderCheck].map((Icon, i) => (
        <span key={i}>
          <Icon size={32} />
          <small>
            {
              (kind === "install"
                ? ["Release", "Verify", "Install", "Check tools"]
                : ["URL", "Validate", "Stage", "Publish"])[i]
            }
          </small>
          {i < 3 && <ArrowRight className="motion-static-arrow" size={16} />}
        </span>
      ))}
    </div>
  );
}
class IllustrationBoundary extends Component<
  { children: ReactNode; fallback: ReactNode },
  { failed: boolean }
> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  render() {
    return this.state.failed ? this.props.fallback : this.props.children;
  }
}
export function MotionIllustration({
  kind = "install",
  platform = "Linux + Windows",
}: {
  kind?: "install" | "security";
  platform?: string;
}) {
  const root = useRef<HTMLDivElement>(null);
  const [ready, setReady] = useState(false);
  const [allowed, setAllowed] = useState(false);
  useEffect(() => {
    const element = root.current;
    if (!element) return;
    const media = window.matchMedia("(prefers-reduced-motion: reduce)");
    const connection = (
      navigator as Navigator & {
        connection?: EventTarget & { saveData?: boolean };
      }
    ).connection;
    const sync = () => setAllowed(!media.matches && !connection?.saveData);
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting) {
          setReady(true);
          observer.disconnect();
        }
      },
      { rootMargin: "150px" },
    );
    observer.observe(element);
    sync();
    media.addEventListener("change", sync);
    connection?.addEventListener("change", sync);
    return () => {
      observer.disconnect();
      media.removeEventListener("change", sync);
      connection?.removeEventListener("change", sync);
    };
  }, []);
  const fallback = <StaticDiagram kind={kind} />;
  return (
    <div
      ref={root}
      className={"motion-illustration motion-" + kind}
      role="img"
      aria-label={
        kind === "install"
          ? "Illustration: obtain the release binary, verify integrity, install for your user and check dependencies."
          : "Illustration: validate the URL and request, use private staging, then publish to the selected destination."
      }
    >
      {ready && allowed ? (
        <IllustrationBoundary fallback={fallback}>
          <Suspense fallback={fallback}>
            <Composition kind={kind} platform={platform} />
          </Suspense>
        </IllustrationBoundary>
      ) : (
        fallback
      )}
    </div>
  );
}
