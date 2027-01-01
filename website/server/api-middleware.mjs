const APPROVED_ORIGINS = new Set(["https://protubex.vercel.app"]);

function isAllowedOrigin(origin) {
  if (!origin) return false;
  if (APPROVED_ORIGINS.has(origin)) return true;
  const configured = (process.env.VITE_SITE_URL || "").trim();
  if (configured) {
    try {
      if (origin === new URL(configured).origin) return true;
    } catch {
      /* Ignore invalid configured origin */
    }
  }
  try {
    const parsed = new URL(origin);
    return (
      parsed.protocol === "http:" &&
      (parsed.hostname === "localhost" || parsed.hostname === "127.0.0.1")
    );
  } catch {
    return false;
  }
}

/**
 * Applies CORS headers first before any request validation or business logic.
 */
export function applyCorsFirst(req, res) {
  const origin = req?.headers?.origin;
  res.setHeader("Vary", "Origin");
  if (isAllowedOrigin(origin)) {
    res.setHeader("Access-Control-Allow-Origin", origin);
  } else if (!origin) {
    res.setHeader("Access-Control-Allow-Origin", "https://protubex.vercel.app");
  }
  res.setHeader("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS");
  res.setHeader("Access-Control-Allow-Headers", "Content-Type");
}

/**
 * Standard API middleware pipeline:
 * 1. CORS headers & preflight first
 * 2. Security headers & method/query validation
 * 3. Route handler
 * 4. Global JSON error fallback last
 */
export function withApiMiddleware(handler, { allowQuery = false } = {}) {
  return async function apiHandler(req, res) {
    applyCorsFirst(req, res);
    res.setHeader("X-Content-Type-Options", "nosniff");
    res.setHeader("Content-Type", "application/json; charset=utf-8");

    if (req.method === "OPTIONS") {
      res.statusCode = 204;
      res.end();
      return;
    }

    if (req.method !== "GET" && req.method !== "HEAD") {
      res.setHeader("Allow", "GET, HEAD, OPTIONS");
      res.statusCode = 405;
      res.end(JSON.stringify({ error: "Method not allowed" }));
      return;
    }

    if (!allowQuery && new URL(req.url, "http://localhost").search) {
      res.statusCode = 400;
      res.end(JSON.stringify({ error: "Query parameters are not supported" }));
      return;
    }

    try {
      await handler(req, res);
    } catch {
      res.setHeader("Cache-Control", "no-store");
      res.statusCode = 500;
      res.end(JSON.stringify({ error: "Internal server error" }));
    }
  };
}
