import { useRef, useState } from "react";
import { Link, NavLink, useParams } from "react-router-dom";
import {
  ArrowLeft,
  ArrowRight,
  BookOpen,
  Search,
  ChevronDown,
  TerminalSquare,
  Monitor,
  Wifi,
  Settings,
  LifeBuoy,
  Trash2,
  PackageCheck,
  KeyRound,
  Download,
} from "lucide-react";
import { usePageMotion } from "../hooks/usePageMotion";
import { docs } from "../docs-content";
import { docLinks, REPO } from "../config";
import { Command } from "../components/Command";
import { Meta } from "../components/Meta";
import { Requirements } from "../components/Requirements";
import { External } from "../App";
import { RouteVisual, type RouteVisualKind } from "../components/RouteVisual";

const docVisuals: Record<string, RouteVisualKind> = {
  installation: "fate",
  cli: "ascii",
  browser: "lonely",
  lan: "spoiler",
  lifecycle: "cid",
  configuration: "cid",
  troubleshooting: "chuunibyou",
  uninstall: "fate",
  instagram: "bocchi",
};
export default function Docs() {
  const { section } = useParams();
  const root = useRef<HTMLDivElement>(null);
  usePageMotion(root, section || "docs");
  const [query, setQuery] = useState("");
  const [browse, setBrowse] = useState(false);
  const [os, setOS] = useState("All platforms");
  const doc = section ? docs[section] : undefined;
  const results = Object.entries(docs).filter(([, d]) =>
    (
      d.title +
      " " +
      d.intro +
      " " +
      d.sections.map((s) => s.title + " " + s.text.join(" ")).join(" ")
    )
      .toLowerCase()
      .includes(query.toLowerCase()),
  );
  if (section && !doc)
    return (
      <div className="container error-page">
        <Meta
          title="Guide not found"
          description="Browse the ProTube documentation."
          noindex
        />
        <h1 tabIndex={-1}>Guide not found</h1>
        <Link to="/docs" className="button primary">
          Browse documentation
        </Link>
      </div>
    );
  const sections = doc?.sections
    .map((s, i) => ({ ...s, index: i }))
    .filter(
      (s) =>
        section !== "installation" ||
        os === "All platforms" ||
        !s.title.startsWith("Install on ") ||
        s.title === "Install on " + os,
    );
  const index = docLinks.findIndex(([slug]) => slug === section);
  return (
    <div
      className={
        "container docs-layout " + (doc ? "docs-guide" : "docs-overview")
      }
      ref={root}
    >
      <Meta
        title={doc?.title || "Documentation"}
        description={
          doc?.intro ||
          "Practical ProTube guides for installation, terminal and browser workflows, mobile access, settings, and troubleshooting."
        }
      />
      <aside className="docs-sidebar">
        <Link className="docs-home" to="/docs">
          <BookOpen size={18} />
          Documentation
        </Link>
        <label className="search-field">
          <Search size={16} />
          <input
            aria-label="Search documentation"
            placeholder="Find a guide…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </label>
        {!query && (
          <button
            className="docs-browse"
            aria-expanded={browse}
            aria-controls="guide-navigation"
            onClick={() => setBrowse(!browse)}
          >
            Browse guides <ChevronDown size={17} />
          </button>
        )}
        {query ? (
          <div className="search-results" role="status">
            <p>{results.length} matching guides</p>
            {results.map(([slug, d]) => (
              <Link
                onClick={() => setQuery("")}
                key={slug}
                to={"/docs/" + slug}
              >
                {d.title}
                <ArrowRight size={13} />
              </Link>
            ))}
            {!results.length && <p>Try “LAN”, “PATH”, or “storage”.</p>}
          </div>
        ) : (
          <nav
            aria-label="Documentation"
            id="guide-navigation"
            className={browse ? "guide-nav expanded" : "guide-nav"}
          >
            {docLinks.map(([slug, label]) => (
              <NavLink
                to={"/docs/" + slug}
                key={slug}
                onClick={() => setBrowse(false)}
              >
                {label}
              </NavLink>
            ))}
          </nav>
        )}
        <External
          className={browse ? "docs-source expanded" : "docs-source"}
          href={REPO + "/tree/v0.2.0/docs"}
        >
          v0.2.0 source documentation ↗
        </External>
      </aside>
      <article className="docs-content">
        {doc ? (
          <>
            <div className="breadcrumb">
              <Link to="/docs">Documentation</Link>
              <span>/</span>
              {doc.title}
            </div>
            <div className="guide-heading" data-page-title>
              <h1 tabIndex={-1}>{doc.title}</h1>
              <p className="article-intro">{doc.intro}</p>
              <div className="guide-meta">
                <BookOpen size={15} />
                <span>{doc.sections.length} topics</span>
                <span>ProTube v0.2.0</span>
                <Link to="/contact">
                  Get help <ArrowRight size={13} />
                </Link>
              </div>
            </div>
            <RouteVisual kind={docVisuals[section ?? ""] ?? "bocchi"} />
            {section === "installation" && (
              <div
                className="segmented doc-os"
                role="group"
                aria-label="Installation platform"
              >
                {["All platforms", "Linux", "Windows"].map((label) => (
                  <button
                    key={label}
                    aria-pressed={os === label}
                    onClick={() => setOS(label)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            )}
            <nav className="on-this-page" aria-label="On this page">
              <strong>On this page</strong>
              {sections?.map((s) => (
                <a key={s.title} href={"#section-" + s.index}>
                  {s.title}
                </a>
              ))}
            </nav>
            {sections?.map((s) => (
              <section key={s.title} id={"section-" + s.index}>
                <h2>{s.title}</h2>
                {s.text.map((t) => (
                  <p key={t}>{t}</p>
                ))}
                {section === "installation" &&
                  s.title === "Runtime dependencies" && <Requirements />}
                {s.code && (
                  <Command
                    code={s.code}
                    shell={s.shell}
                    expected={s.expected}
                  />
                )}
              </section>
            ))}
            <div className="article-pagination">
              {index > 0 ? (
                <Link to={"/docs/" + docLinks[index - 1][0]}>
                  <ArrowLeft size={17} />
                  <span>
                    Previous
                    <br />
                    <strong>{docLinks[index - 1][1]}</strong>
                  </span>
                </Link>
              ) : (
                <Link to="/docs">
                  <ArrowLeft size={17} />
                  Documentation overview
                </Link>
              )}
              {index < docLinks.length - 1 && (
                <Link to={"/docs/" + docLinks[index + 1][0]}>
                  <span>
                    Next
                    <br />
                    <strong>{docLinks[index + 1][1]}</strong>
                  </span>
                  <ArrowRight size={17} />
                </Link>
              )}
            </div>
          </>
        ) : (
          <>
            <div className="handbook-heading" data-page-title>
              <span className="eyebrow">Documentation · v0.2.0</span>
              <h1 tabIndex={-1}>
                A little guidance.
                <br />A lot of control.
              </h1>
              <p className="article-intro">
                From your first installation to a host that feels like yours.
                These guides follow the v0.2.0 application and scripts.
              </p>
            </div>
            <div className="handbook-start" data-page-art>
              <span className="handbook-start-icon">
                <PackageCheck size={32} />
              </span>
              <div>
                <h2>Your first download starts here.</h2>
                <p>
                  Choose a platform, inspect the installer, then check your
                  runtime tools.
                </p>
                <Link className="text-link" to="/docs/installation">
                  Follow the installation guide <ArrowRight size={17} />
                </Link>
              </div>
            </div>
            <div className="docs-card-list">
              {docLinks.map(([slug]) => {
                const d = docs[slug];
                if (!d) return null;
                return (
                <Link key={slug} to={"/docs/" + slug}>
                  <span className={"guide-icon guide-icon-" + slug}>
                    {(() => {
                      const Icon =
                        (
                          {
                            installation: Download,
                            cli: TerminalSquare,
                            browser: Monitor,
                            lan: Wifi,
                            configuration: Settings,
                            troubleshooting: LifeBuoy,
                            uninstall: Trash2,
                            lifecycle: PackageCheck,
                            instagram: KeyRound,
                          } as Record<string, typeof BookOpen>
                        )[slug] || BookOpen;
                      return <Icon size={23} />;
                    })()}
                  </span>
                  <span>
                    <h2>{d.title}</h2>
                    <p>{d.intro}</p>
                  </span>
                  <ArrowRight size={22} />
                </Link>
                );
              })}
            </div>
          </>
        )}
      </article>
    </div>
  );
}
