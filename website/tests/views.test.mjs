import { test } from "node:test";
import assert from "node:assert/strict";
import { createTotalViewsService } from "../server/total-views.mjs";
import { withApiMiddleware } from "../server/api-middleware.mjs";
import handler from "../api/views.js";
const env = {
  PROTUBE_ANALYTICS_TOKEN: "test-secret-never-public",
  PROTUBE_ANALYTICS_PROJECT_ID: "prj_test",
  PROTUBE_ANALYTICS_TEAM_ID: "team_test",
};
const reply = (count) =>
  Response.json({ version: 1, data: { pageviews: count, visitors: 9 } });
test("reads lifetime pageviews, not visitors, with a fixed provider URL and no time window", async () => {
  let calls = 0;
  const get = createTotalViewsService({
    env,
    request: async (url, options) => {
      calls++;
      assert.equal(url.origin, "https://api.vercel.com");
      assert.equal(url.searchParams.get("projectId"), "prj_test");
      assert.equal(url.searchParams.get("teamId"), "team_test");
      assert.equal(url.searchParams.has("since"), false);
      assert.equal(url.searchParams.has("until"), false);
      assert.equal(options.redirect, "error");
      assert.equal(
        options.headers.Authorization,
        "Bearer " + env.PROTUBE_ANALYTICS_TOKEN,
      );
      return reply(1234);
    },
  });
  const values = await Promise.all([get(), get(), get()]);
  assert.equal(calls, 1);
  assert.equal(values[0].total, 1234);
  assert.equal(JSON.stringify(values).includes("test-secret"), false);
  assert.equal((await get()).total, 1234);
  assert.equal(calls, 1);
});
test("a new service instance after redeploy reads the same persistent provider count", async () => {
  for (let deployment = 0; deployment < 3; deployment++) {
    const get = createTotalViewsService({
      env,
      request: async () => reply(7000),
    });
    assert.equal((await get()).total, 7000);
  }
});
test("missing settings and preview deployments never call the authenticated provider", async () => {
  for (const config of [
    {},
    { ...env, VERCEL_ENV: "preview" },
    { ...env, PROTUBE_ANALYTICS_PROJECT_ID: "bad/project" },
  ]) {
    const get = createTotalViewsService({
      env: config,
      request: async () => {
        throw new Error("Must not fetch");
      },
    });
    assert.deepEqual(await get(), { total: null, status: "unavailable" });
  }
});
test("valid zero differs from invalid, oversized and failed provider responses", async () => {
  const getZero = createTotalViewsService({
    env,
    request: async () => reply(0),
  });
  assert.equal((await getZero()).total, 0);
  for (const response of [
    reply(-1),
    reply(1.5),
    reply("100"),
    Response.json({ data: { pageviews: 4 } }),
    Response.json({
      version: 1,
      data: { pageviews: Number.MAX_SAFE_INTEGER + 1 },
    }),
    new Response("<html>error</html>"),
    Response.json({ padding: "x".repeat(17000) }),
    new Response("", { status: 401 }),
  ]) {
    const get = createTotalViewsService({ env, request: async () => response });
    assert.deepEqual(await get(), { total: null, status: "unavailable" });
  }
});
test("transient failure uses a bounded stale cache and eventually becomes unavailable", async () => {
  let time = 1000,
    failing = false;
  const get = createTotalViewsService({
    env,
    now: () => time,
    request: async () => {
      if (failing) throw new Error("private failure");
      return reply(500);
    },
  });
  assert.equal((await get()).total, 500);
  failing = true;
  time += 301000;
  assert.equal((await get()).status, "stale");
  time += 3600001;
  assert.deepEqual(await get(), { total: null, status: "unavailable" });
});
test("public handler is read-only, rejects client queries, and discloses no credentials", async () => {
  for (const [method, url, expected] of [
    ["POST", "/api/views", 405],
    ["GET", "/api/views?projectId=evil", 400],
    ["GET", "/api/views", 200],
    ["HEAD", "/api/views", 200],
  ]) {
    const headers = {};
    let body;
    const res = {
      setHeader(k, v) {
        headers[k] = v;
      },
      end(value) {
        body = value;
      },
      statusCode: 0,
    };
    await handler(
      { method, url, headers: { "x-forwarded-for": "203.0.113.5" } },
      res,
    );
    assert.equal(res.statusCode, expected);
    assert.equal(headers["X-Content-Type-Options"], "nosniff");
    assert.equal(String(body).includes("test-secret"), false);
    if (method === "HEAD") assert.equal(body, undefined);
  }
});

test("team slug works without requiring the owner to find a team ID", async () => {
  const get = createTotalViewsService({
    env: {
      ...env,
      PROTUBE_ANALYTICS_TEAM_ID: undefined,
      PROTUBE_ANALYTICS_TEAM_SLUG: "chandans-projects-5ba0efd3",
    },
    request: async (url) => {
      assert.equal(url.searchParams.get("slug"), "chandans-projects-5ba0efd3");
      assert.equal(url.searchParams.has("teamId"), false);
      return reply(5);
    },
  });
  assert.equal((await get()).total, 5);
});

test("Vercel system project ID is reused when no explicit project override is set", async () => {
  const get = createTotalViewsService({
    env: {
      ...env,
      PROTUBE_ANALYTICS_PROJECT_ID: undefined,
      VERCEL_PROJECT_ID: "prj_automatic",
    },
    request: async (url) => {
      assert.equal(url.searchParams.get("projectId"), "prj_automatic");
      return reply(20);
    },
  });
  assert.equal((await get()).total, 20);
});

test("middleware applies CORS headers first, handles OPTIONS preflight, and catches errors last", async () => {
  const mw = withApiMiddleware(async () => {
    throw new Error("boom");
  });

  const makeRes = () => {
    const headers = {};
    let body;
    return {
      headers,
      statusCode: 0,
      setHeader: (k, v) => {
        headers[k] = v;
      },
      end: (chunk) => {
        body = chunk;
      },
      getBody: () => body,
    };
  };

  const optRes = makeRes();
  await mw(
    { method: "OPTIONS", url: "/api/views", headers: { origin: "https://protubex.vercel.app" } },
    optRes,
  );
  assert.equal(optRes.statusCode, 204);
  assert.equal(optRes.headers["Access-Control-Allow-Origin"], "https://protubex.vercel.app");

  const errRes = makeRes();
  await mw(
    { method: "GET", url: "/api/views", headers: { origin: "https://evil.example" } },
    errRes,
  );
  assert.equal(errRes.statusCode, 500);
  assert.equal(errRes.headers["Access-Control-Allow-Origin"], undefined);
  assert.equal(errRes.getBody(), JSON.stringify({ error: "Internal server error" }));
});
