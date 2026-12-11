import Markdown from "react-markdown";
import { REPO } from "../config";
/** Remote release content is Markdown only: no raw HTML, remote images or unsafe protocols. */
export default function ReleaseNotes({ body }: { body: string }) {
  return (
    <div className="release-notes">
      <Markdown
        skipHtml
        urlTransform={(value) => {
          try {
            const url = new URL(value, REPO + "/");
            return url.protocol === "https:" ? url.href : "";
          } catch {
            return "";
          }
        }}
        components={{
          h1: ({ children }) => <h3>{children}</h3>,
          h2: ({ children }) => <h3>{children}</h3>,
          h3: ({ children }) => <h3>{children}</h3>,
          a: ({ href, children }) =>
            href ? (
              <a href={href} target="_blank" rel="noopener noreferrer">
                {children}
              </a>
            ) : (
              <span>{children}</span>
            ),
          img: () => null,
        }}
      >
        {body || "Open the full GitHub release for notes."}
      </Markdown>
    </div>
  );
}
