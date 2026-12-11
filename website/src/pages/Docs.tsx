import { useState } from "react";
import { Link, NavLink, useParams } from "react-router-dom";
import { ArrowLeft, ArrowRight, BookOpen, Search } from "lucide-react";
import { docs } from "../docs-content";
import { docLinks, REPO } from "../config";
import { Command } from "../components/Command";
import { Meta } from "../components/Meta";
import { Requirements } from "../components/Requirements";
import { External } from "../App";
export default function Docs() {
  const { section } = useParams();
  const [query, setQuery] = useState("");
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
    <div className="container docs-layout">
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
          <nav aria-label="Documentation">
            {docLinks.map(([slug, label]) => (
              <NavLink to={"/docs/" + slug} key={slug}>
                {label}
              </NavLink>
            ))}
          </nav>
        )}
        <External className="docs-source" href={REPO + "/tree/v0.1.5/docs"}>
          v0.1.5 source documentation ↗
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
            <h1 tabIndex={-1}>{doc.title}</h1>
            <p className="article-intro">{doc.intro}</p>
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
            <h1 tabIndex={-1}>
              A little guidance.
              <br />A lot of control.
            </h1>
            <p className="article-intro">
              From your first installation to a host that feels like yours.
              These guides follow the published v0.1.5 application and scripts.
            </p>
            <div className="docs-card-list">
              {Object.entries(docs).map(([slug, d]) => (
                <Link key={slug} to={"/docs/" + slug}>
                  <span>
                    <h2>{d.title}</h2>
                    <p>{d.intro}</p>
                  </span>
                  <ArrowRight size={22} />
                </Link>
              ))}
            </div>
          </>
        )}
      </article>
    </div>
  );
}
