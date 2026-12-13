const TTL = 300_000;
const STALE = 3_600_000;

/** The provider owns the durable count; this cache only avoids repeated reads. */
export function createTotalViewsService({
  env = process.env,
  request = fetch,
  now = Date.now,
} = {}) {
  let cached;
  let pending;
  let retryAfter = 0;
  async function refresh() {
    const token = env.PROTUBE_ANALYTICS_TOKEN;
    const project = env.PROTUBE_ANALYTICS_PROJECT_ID || env.VERCEL_PROJECT_ID;
    const team = env.PROTUBE_ANALYTICS_TEAM_ID;
    const slug = env.PROTUBE_ANALYTICS_TEAM_SLUG;
    if (
      !token ||
      !project ||
      env.VERCEL_ENV === "preview" ||
      env.VERCEL_ENV === "development"
    )
      return { total: null, status: "unavailable" };
    if (
      !/^[\w-]{1,128}$/.test(project) ||
      (team && !/^[\w-]{1,128}$/.test(team)) ||
      (!team && slug && !/^[a-zA-Z0-9-]{1,128}$/.test(slug))
    )
      return { total: null, status: "unavailable" };
    const url = new URL(
      "https://api.vercel.com/v1/query/web-analytics/visits/count",
    );
    url.searchParams.set("projectId", project);
    if (team) url.searchParams.set("teamId", team);
    else if (slug && /^[a-zA-Z0-9-]{1,128}$/.test(slug))
      url.searchParams.set("slug", slug);
    try {
      const response = await request(url, {
        headers: {
          Authorization: `Bearer ${token}`,
          Accept: "application/json",
        },
        redirect: "error",
        signal: AbortSignal.timeout(4000),
      });
      if (
        !response.ok ||
        !response.headers.get("content-type")?.includes("application/json")
      )
        throw new Error("Unavailable");
      const reader = response.body.getReader();
      let size = 0;
      const chunks = [];
      try {
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          size += value.byteLength;
          if (size > 16_384) throw new Error("Oversized response");
          chunks.push(value);
        }
      } finally {
        await reader.cancel().catch(() => {});
      }
      const bytes = new Uint8Array(size);
      let offset = 0;
      for (const chunk of chunks) {
        bytes.set(chunk, offset);
        offset += chunk.byteLength;
      }
      const data = JSON.parse(new TextDecoder().decode(bytes));
      const total = data?.data?.pageviews;
      if (data.version !== 1 || !Number.isSafeInteger(total) || total < 0)
        throw new Error("Invalid response");
      cached = { total, updatedAt: now() };
      retryAfter = 0;
      return { ...cached, status: "available" };
    } catch {
      retryAfter = now() + 30_000;
      return cached && now() - cached.updatedAt < STALE
        ? { ...cached, status: "stale" }
        : { total: null, status: "unavailable" };
    }
  }
  return async function getTotal() {
    if (cached && now() - cached.updatedAt < TTL)
      return { ...cached, status: "available" };
    if (now() < retryAfter)
      return cached && now() - cached.updatedAt < STALE
        ? { ...cached, status: "stale" }
        : { total: null, status: "unavailable" };
    if (!pending)
      pending = refresh().finally(() => {
        pending = undefined;
      });
    return pending;
  };
}
