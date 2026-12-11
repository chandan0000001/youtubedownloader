import assert from "node:assert/strict";
import { displayPath } from "../src/utils/format.ts";
assert.equal(displayPath(String.raw`\\?\C:\Users\name\video.mp4`), String.raw`C:\Users\name\video.mp4`);
assert.equal(displayPath(String.raw`\\?\UNC\server\share\video.mp4`), String.raw`\\server\share\video.mp4`);
assert.equal(displayPath("/home/user/video.mp4"), "/home/user/video.mp4");
