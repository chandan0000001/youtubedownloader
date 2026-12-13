import assert from "node:assert/strict";
import {
  isIndiaDaytime,
  millisecondsUntilIndiaThemeChange,
} from "../src/theme-schedule.ts";

const instant = (utc: string) => new Date(utc);

assert.equal(isIndiaDaytime(instant("2026-12-14T01:29:00Z")), false); // 06:59 IST
assert.equal(isIndiaDaytime(instant("2026-12-14T01:30:00Z")), true); // 07:00 IST
assert.equal(isIndiaDaytime(instant("2026-12-14T10:29:00Z")), true); // 15:59 IST
assert.equal(isIndiaDaytime(instant("2026-12-14T10:30:00Z")), false); // 16:00 IST

assert.equal(
  millisecondsUntilIndiaThemeChange(instant("2026-12-14T01:29:00Z")),
  60_000,
);
assert.equal(
  millisecondsUntilIndiaThemeChange(instant("2026-12-14T10:30:00Z")),
  15 * 60 * 60_000,
);
console.log("India-time theme schedule: 6 assertions passed");
