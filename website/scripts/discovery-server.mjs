import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import views from "../api/views.js";
import { paths } from "./generate-meta.mjs";
export function discoveryServer() {
  return {
    name: "protube-discovery-responses",
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        if ((req.url || "").split("?")[0] === "/api/views") {
          void views(req, res).catch(next);
          return;
        }
        next();
      });
    },
    configurePreviewServer(server) {
      const directory = resolve(server.config.root, server.config.build.outDir);
      server.middlewares.use((req, res, next) => {
        const path = (req.url || "").split("?")[0];
        // These early static responses must retain the same configured security
        // headers as Vite's normal preview responses.
        for (const [key, value] of Object.entries(
          server.config.preview.headers || {},
        )) {
          if (value !== undefined) res.setHeader(key, value);
        }
        if (path === "/api/views") {
          void views(req, res).catch(next);
          return;
        }
        const page = paths.includes(path)
          ? path === "/"
            ? "/index.html"
            : path + "/index.html"
          : undefined;
        const type = page
          ? "text/html; charset=utf-8"
          : path === "/llms.txt"
            ? "text/plain; charset=utf-8"
            : path === "/.well-known/ard.json"
              ? "application/ard+json; charset=utf-8"
              : /^\/docs\/[a-z-]+\.md$/.test(path)
                ? "text/markdown; charset=utf-8"
                : undefined;
        if (!type) {
          if (path.startsWith("/.well-known/")) {
            res.statusCode = 404;
            res.end("Not found");
            return;
          }
          next();
          return;
        }
        try {
          const data = readFileSync(resolve(directory, "." + (page || path)));
          res.setHeader("Content-Type", type);
          res.setHeader("Cache-Control", "public, max-age=3600");
          res.end(req.method === "HEAD" ? undefined : data);
        } catch {
          res.statusCode = 404;
          res.setHeader("Content-Type", "text/plain; charset=utf-8");
          res.end("Not found");
        }
      });
    },
  };
}
