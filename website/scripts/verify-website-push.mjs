import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

export function validateWebsitePush(paths, message) {
  if (!paths.length)
    throw new Error("No committed website changes in the proposed push.");
  if (
    paths.some(
      (path) =>
        !path.startsWith("website/") ||
        path.split("/").some((part) => part === ".."),
    )
  )
    throw new Error(
      "This push includes application or CI files. Do not skip their validation as a website-only push.",
    );
  if (!/\[(?:skip ci|ci skip)\]/.test(message))
    throw new Error(
      "The latest website-only commit must contain [skip ci] to prevent CircleCI push execution.",
    );
  return "Website-only committed range verified; CircleCI skip marker present. Nothing was pushed.";
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  try {
    const git = (args) =>
      execFileSync("git", args, {
        encoding: "utf8",
        timeout: 5000,
        stdio: ["ignore", "pipe", "pipe"],
      }).trim();
    const base = git(["rev-parse", "--verify", "@{upstream}"]);
    const paths = git(["diff", "--name-only", base + "...HEAD", "--"])
      .split("\n")
      .filter(Boolean);
    const message = git(["log", "-1", "--format=%B"]);
    console.log(validateWebsitePush(paths, message));
  } catch (error) {
    console.error(error.message);
    console.error(
      "Commit website-only work with [skip ci] and configure its remote tracking branch before running this check. This command never commits or pushes.",
    );
    process.exitCode = 1;
  }
}
