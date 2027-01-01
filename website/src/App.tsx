import { Component, Suspense, lazy, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { Link, NavLink, Route, Routes, useLocation, useNavigate } from "react-router-dom";
import {
  ArrowUpRight,
  AudioLines,
  Github,
  Menu,
  Moon,
  Sun,
  X,
} from "lucide-react";
import { LazyMotion, domAnimation, m } from "motion/react";
import { fallback, fetchRelease, parseRelease } from "./release";
import type { Release } from "./release";
import { REPO, TELEGRAM } from "./config";
import Home from "./pages/Home";
import { WebsiteAnalytics } from "./components/WebsiteAnalytics";
import { NavigationMarker } from "./components/NavigationMarker";
import {
  isIndiaDaytime,
  millisecondsUntilIndiaThemeChange,
} from "./theme-schedule";
import { resolveCanonicalRoute } from "./middleware";
const Walkthrough = lazy(() => import("./pages/Walkthrough"));
const Downloads = lazy(() => import("./pages/Downloads"));
const Docs = lazy(() => import("./pages/Docs"));
const Info = lazy(() => import("./pages/Info"));
const Support = lazy(() => import("./pages/Support"));
export type ReleaseState = {
  release: Release;
  status: "loading" | "live" | "cached" | "fallback";
  retry: () => void;
};
function useRelease(): ReleaseState {
  const [release, setRelease] = useState(fallback);
  const [status, setStatus] = useState<ReleaseState["status"]>("loading");
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    const controller = new AbortController();
    try {
      const cache = JSON.parse(
        localStorage.getItem("protube-release") || "null",
      );
      if (
        cache &&
        Date.now() - cache.saved >= 0 &&
        Date.now() - cache.saved < 3600000 &&
        attempt === 0
      ) {
        const cachedRelease = parseRelease(cache.raw);
        if (
          cachedRelease.version.localeCompare(fallback.version, "en", {
            numeric: true,
          }) >= 0
        ) {
          setRelease(cachedRelease);
          setStatus("cached");
          return;
        }
      }
    } catch {
      /* Storage is optional. */
    }
    setStatus("loading");
    fetchRelease(controller.signal)
      .then((r) => {
        const chosen =
          r.version.localeCompare(fallback.version, "en", {
            numeric: true,
          }) >= 0
            ? r
            : fallback;
        setRelease(chosen);
        setStatus("live");
        try {
          localStorage.setItem(
            "protube-release",
            JSON.stringify({
              saved: Date.now(),
              raw: { ...chosen, tag_name: chosen.version },
            }),
          );
        } catch {
          /* Private browsing may block storage. */
        }
      })
      .catch(() => {
        if (!controller.signal.aborted) {
          setRelease(fallback);
          setStatus("fallback");
        }
      });
    return () => controller.abort();
  }, [attempt]);
  return { release, status, retry: () => setAttempt((x) => x + 1) };
}
function Brand() {
  return (
    <span className="brand">
      <span className="brand-mark" aria-hidden="true">
        <AudioLines size={25} />
      </span>
      ProTube<span className="brand-dot">.</span>
    </span>
  );
}
export function External({
  href,
  children,
  className,
  ariaLabel,
}: {
  href: string;
  children: ReactNode;
  className?: string;
  ariaLabel?: string;
}) {
  return (
    <a
      href={href}
      aria-label={ariaLabel}
      className={className}
      target="_blank"
      rel="noopener noreferrer"
    >
      {children}
    </a>
  );
}
export class ErrorBoundary extends Component<
  { children: ReactNode },
  { error: boolean }
> {
  state = { error: false };
  static getDerivedStateFromError() {
    return { error: true };
  }
  render() {
    return this.state.error ? (
      <main className="container error-page">
        <h1>Something didn’t load.</h1>
        <p>
          Reload the page to try again. Your local ProTube application is
          independent of this website.
        </p>
        <button className="button primary" onClick={() => location.reload()}>
          Reload website
        </button>
      </main>
    ) : (
      this.props.children
    );
  }
}
function Layout() {
  const location = useLocation();
  const navigate = useNavigate();
  const firstRoute = useRef(true);
  const state = useRelease();
  const [menu, setMenu] = useState(false);
  const [light, setLight] = useState(() => isIndiaDaytime());
  useEffect(() => {
    const canonical = resolveCanonicalRoute(location.pathname, location.hash);
    if (canonical) {
      navigate(canonical, { replace: true });
    }
  }, [location.pathname, location.hash, navigate]);
  useEffect(() => {
    document.documentElement.dataset.theme = light ? "light" : "dark";
    document
      .querySelector('meta[name="theme-color"]')
      ?.setAttribute("content", light ? "#f5f4f0" : "#111113");
    const timer = window.setTimeout(() => {
      setLight(isIndiaDaytime());
    }, millisecondsUntilIndiaThemeChange() + 25);
    return () => window.clearTimeout(timer);
  }, [light]);
  useEffect(() => {
    setMenu(false);
    window.scrollTo(0, 0);
    if (firstRoute.current) {
      firstRoute.current = false;
      return;
    }
    document.querySelector<HTMLElement>("main")?.focus({ preventScroll: true });
  }, [location.pathname]);
  return (
    <>
      <a className="skip-link" href="#main">
        Skip to content
      </a>
      <WebsiteAnalytics />
      <header className="site-header">
        <div className="container nav-inner">
          <Link className="brand-link" to="/" aria-label="ProTube home">
            <Brand />
          </Link>
          <nav
            aria-label="Main navigation"
            className={menu ? "main-nav open" : "main-nav"}
          >
            <NavLink to="/download">Download</NavLink>
            <NavLink to="/docs">Documentation</NavLink>
            <NavLink to="/changelog">Changelog</NavLink>
            <NavLink to="/security">Security</NavLink>
            <NavigationMarker route={location.pathname} />
          </nav>
          <div className="nav-actions">
            <External
              href={REPO}
              className="github-nav"
              ariaLabel="ProTube on GitHub"
            >
              <Github size={18} />
              <span>GitHub</span>
              <ArrowUpRight size={13} />
            </External>
            <button
              className="icon-button"
              title="Automatic theme: light 7 AM–4 PM, dark otherwise (GMT+5:30). Manual changes last until the next scheduled switch."
              onClick={() => setLight(!light)}
              aria-label={
                light ? "Switch to dark theme" : "Switch to light theme"
              }
            >
              {light ? <Moon size={18} /> : <Sun size={18} />}
            </button>
            <button
              className="icon-button mobile-menu"
              aria-label={menu ? "Close navigation" : "Open navigation"}
              aria-expanded={menu}
              onClick={() => setMenu(!menu)}
            >
              {menu ? <X size={20} /> : <Menu size={20} />}
            </button>
          </div>
        </div>
      </header>
      <LazyMotion features={domAnimation}>
        <m.main
          id="main"
          tabIndex={-1}
          key={location.pathname}
          initial={false}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.2 }}
        >
          <Suspense
            fallback={
              <div className="container route-loading" role="status">
                Opening page…
              </div>
            }
          >
            <Routes>
              <Route path="/" element={<Home release={state.release} />} />
              <Route path="/showcase" element={<Walkthrough />} />
              <Route path="/download" element={<Downloads state={state} />} />
              <Route
                path="/download/:platform"
                element={<Downloads state={state} />}
              />
              <Route path="/docs" element={<Docs />} />
              <Route path="/docs/:section" element={<Docs />} />
              <Route path="/support" element={<Support />} />
              {["changelog", "security", "privacy", "terms", "contact"].map(
                (path) => (
                  <Route
                    key={path}
                    path={"/" + path}
                    element={<Info release={state.release} />}
                  />
                ),
              )}
              <Route path="*" element={<Info notFound />} />
            </Routes>
          </Suspense>
        </m.main>
      </LazyMotion>
      <footer className="site-footer container site-footer-redesign">
        <div className="footer-top">
          <Link to="/" aria-label="ProTube home">
            <Brand />
          </Link>
          <p>
            A local studio for your media.
            <br />
            Built with Rust. Made to run on your machine.
          </p>
          <Link className="text-link" to="/download">
            Find your download <ArrowUpRight size={16} />
          </Link>
        </div>
        <div className="footer-resources">
          <div>
            <strong>Get ProTube</strong>
            <Link to="/download/linux">Linux</Link>
            <Link to="/download/windows">Windows</Link>
            <Link to="/download/macos">macOS source guide</Link>
          </div>
          <div>
            <strong>Make it yours</strong>
            <Link to="/docs/installation">Installation & setup</Link>
            <Link to="/docs/cli">Terminal workflows</Link>
            <Link to="/docs/browser">Browser studio</Link>
            <Link to="/docs/lan">Mobile & LAN</Link>
          </div>
          <div>
            <strong>Stay in control</strong>
            <Link to="/docs/lifecycle">Install, update & remove</Link>
            <Link to="/docs/instagram">Instagram authentication</Link>
            <Link to="/security">Security boundaries</Link>
            <Link to="/changelog">Release history</Link>
          </div>
          <div>
            <strong>Build together</strong>
            <External href={REPO}>
              Explore the source <ArrowUpRight size={12} />
            </External>
            <External href={REPO + "/issues"}>
              Report an issue <ArrowUpRight size={12} />
            </External>
            <Link to="/contact">Contact & support</Link>
            <a
              href="https://www.findalternate.com/protube?ref=badge"
              target="_blank"
              rel="noopener noreferrer"
              className="findalternate-badge"
            >
              <img
                src="https://www.findalternate.com/api/badge?theme=dark"
                alt="Featured on FindAlternate"
                width={220}
                height={54}
              />
            </a>
          </div>
        </div>
        <div className="footer-bottom">
          <span>© {new Date().getFullYear()} ProTube contributors</span>
          <div>
            <Link to="/privacy">Privacy</Link>
            <Link to="/terms">Terms</Link>
            <Link to="/contact">Contact</Link>
            <Link to="/support">Support ProTube</Link>
            <External href={TELEGRAM}>
              Telegram <ArrowUpRight size={12} />
            </External>
            <External href={REPO + "/issues"}>Report an issue</External>
          </div>
        </div>
      </footer>
    </>
  );
}
export default function App() {
  return (
    <ErrorBoundary>
      <Layout />
    </ErrorBoundary>
  );
}
