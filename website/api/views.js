import { withApiMiddleware } from "../server/api-middleware.mjs";
import { createTotalViewsService } from "../server/total-views.mjs";

const getTotal = createTotalViewsService();

export default withApiMiddleware(async function views(req, res) {
  const result = await getTotal();
  res.setHeader(
    "Cache-Control",
    result.total === null
      ? "no-store"
      : "public, max-age=0, s-maxage=300, stale-while-revalidate=3600",
  );
  res.statusCode = 200;
  res.end(req.method === "HEAD" ? undefined : JSON.stringify(result));
});
