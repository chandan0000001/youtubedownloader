import { routePaths } from "./config.ts";

const LEGACY_HASH_ROUTES: Record<string, string> = {
  "#support": "/support",
};

/**
 * Normalizes incoming paths (strips trailing slashes except `/`) and maps
 * legacy hash anchors (such as `/#support`) to their canonical route.
 */
export function resolveCanonicalRoute(pathname: string, hash: string): string | null {
  if (pathname === "/" && hash && LEGACY_HASH_ROUTES[hash]) {
    return LEGACY_HASH_ROUTES[hash];
  }
  if (pathname.length > 1 && pathname.endsWith("/")) {
    const trimmed = pathname.replace(/\/+$/, "") || "/";
    if (routePaths.includes(trimmed)) {
      return trimmed;
    }
  }
  return null;
}

export function isKnownRoute(pathname: string): boolean {
  return routePaths.includes(pathname);
}
