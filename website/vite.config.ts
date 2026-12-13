import { defineConfig, loadEnv } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import deployment from "./vercel.json" with { type: "json" };
import { discoveryServer } from "./scripts/discovery-server.mjs";
import { resolveSiteOrigin } from "./scripts/site-config.mjs";
export default defineConfig(({ mode }) => ({
  define: {
    "import.meta.env.VITE_VERCEL_ANALYTICS": JSON.stringify(
      process.env.VERCEL_ENV === "production" ? "true" : "false",
    ),
    "import.meta.env.VITE_SITE_URL": JSON.stringify(
      resolveSiteOrigin({
        ...loadEnv(mode, process.cwd(), "VITE_"),
        ...process.env,
      }) || "",
    ),
  },
  plugins: [react(), tailwindcss(), discoveryServer()],
  build: { target: "es2022" },
  preview: {
    headers: Object.fromEntries(
      deployment.headers[0].headers.map(({ key, value }) => [key, value]),
    ),
  },
}));
