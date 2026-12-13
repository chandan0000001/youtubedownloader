export const productionOrigin = "https://protubex.vercel.app";
export function resolveSiteOrigin(env = process.env) {
  if (env.VERCEL_ENV && env.VERCEL_ENV !== "production") return undefined;
  return (
    env.VITE_SITE_URL ||
    (env.VERCEL_ENV === "production" ? productionOrigin : undefined)
  );
}
