import { renderToReadableStream, renderToStaticMarkup } from "react-dom/server";
import { StaticRouter } from "react-router-dom";
import App from "./App";
import { SeoContext, type PageMetadata } from "./seo-context";
import { docs } from "./docs-content";
export async function renderPage(path: string) {
  let metadata: PageMetadata = {
    title: "ProTube",
    description: "ProTube downloads and documentation.",
    noindex: false,
  };
  const collect = (page: PageMetadata) => {
    metadata = page;
  };
  const tree = (
    <SeoContext.Provider value={collect}>
      <StaticRouter location={path}>
        <App />
      </StaticRouter>
    </SeoContext.Provider>
  );
  const stream = await renderToReadableStream(tree);
  await stream.allReady;
  await new Response(stream).text();
  // Lazy route modules are now resolved. A second static pass emits complete
  // visible HTML without streaming fallback templates or inline patch scripts.
  const body = renderToStaticMarkup(tree);
  return { ...metadata, body };
}
export function markdownGuides() {
  return Object.entries(docs).map(([slug, doc]) => ({
    slug,
    text:
      `# ${doc.title}\n\n${doc.intro}\n\n` +
      doc.sections
        .map(
          (section) =>
            `## ${section.title}\n\n${section.text.join("\n\n")}\n\n` +
            (section.code
              ? `\`\`\`${section.shell || "bash"}\n${section.code}\n\`\`\`\n\n`
              : "") +
            (section.expected
              ? `Expected result: ${section.expected}\n\n`
              : ""),
        )
        .join(""),
  }));
}
