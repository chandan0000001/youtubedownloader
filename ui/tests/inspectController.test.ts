import test from "node:test";
import assert from "node:assert/strict";
import { InspectCoordinator } from "../src/utils/inspectController.ts";

test("InspectCoordinator ignores out-of-order stale response and aborts earlier request", () => {
  const coord = new InspectCoordinator();

  const slowUrl = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
  const fastUrl = "https://youtu.be/sRWcJrMTtMI";

  const first = coord.begin(slowUrl, false);
  assert.equal(first.signal.aborted, false);

  // User submits second URL while first request is still pending
  const second = coord.begin(fastUrl, false);
  assert.equal(first.signal.aborted, true, "superseded request must be aborted");
  assert.equal(second.signal.aborted, false);

  // Fast request returns first for fastUrl -> accepted
  assert.equal(coord.isCurrent(second, fastUrl, false), true);

  // Older slow request returns later for slowUrl -> rejected as stale
  assert.equal(coord.isCurrent(first, fastUrl, false), false);
});

test("InspectCoordinator invalidates in-flight request when user edits URL or toggles playlist", () => {
  const coord = new InspectCoordinator();
  const submittedUrl = "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL1234567890";

  const req = coord.begin(submittedUrl, false);
  assert.equal(coord.isCurrent(req, submittedUrl, false), true);

  // User edits query before response resolves
  coord.invalidate();
  assert.equal(req.signal.aborted, true);
  assert.equal(coord.isCurrent(req, "https://www.youtube.com/watch?v=otherVideo1", false), false);
  assert.equal(coord.isCurrent(req, submittedUrl, false), false);
});
