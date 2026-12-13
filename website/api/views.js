import { createTotalViewsService } from "../server/total-views.mjs";
const getTotal = createTotalViewsService();
export default async function views(req, res) {
  res.setHeader("Content-Type", "application/json; charset=utf-8");
  res.setHeader("X-Content-Type-Options", "nosniff");
  if (req.method !== "GET" && req.method !== "HEAD") {
    res.setHeader("Allow", "GET, HEAD");
    res.statusCode = 405;
    res.end(JSON.stringify({ error: "Method not allowed" }));
    return;
  }
  // Fixed, read-only query: no client-selected projects, tokens or increments.
  if (new URL(req.url, "http://localhost").search) {
    res.statusCode = 400;
    res.end(JSON.stringify({ error: "Query parameters are not supported" }));
    return;
  }
  const result = await getTotal();
  res.setHeader(
    "Cache-Control",
    result.total === null
      ? "no-store"
      : "public, max-age=0, s-maxage=300, stale-while-revalidate=3600",
  );
  res.statusCode = 200;
  res.end(req.method === "HEAD" ? undefined : JSON.stringify(result));
}
