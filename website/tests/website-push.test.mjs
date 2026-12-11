import { test } from "node:test";
import assert from "node:assert/strict";
import { validateWebsitePush } from "../scripts/verify-website-push.mjs";
test("website-only commits must carry a CircleCI skip marker", () => {
  assert.match(
    validateWebsitePush(
      ["website/src/App.tsx", "website/public/media/demo.mp4"],
      "Improve website [skip ci]",
    ),
    /Nothing was pushed/,
  );
  assert.match(
    validateWebsitePush(["website/README.md"], "Docs\n\n[ci skip]"),
    /verified/,
  );
  assert.throws(
    () => validateWebsitePush(["website/src/App.tsx"], "Improve website"),
    /skip ci/,
  );
});
test("mixed application or CI pushes cannot be treated as website-only", () => {
  for (const path of [
    "Cargo.toml",
    "ui/src/App.tsx",
    ".circleci/scripts/route_pipeline.py",
    "website/../Cargo.toml",
    "ProTube_How_It_Works_1080p60.mp4",
  ])
    assert.throws(
      () => validateWebsitePush(["website/src/App.tsx", path], "[skip ci]"),
      /application or CI/,
    );
  assert.throws(() => validateWebsitePush([], "[skip ci]"), /No committed/);
});
