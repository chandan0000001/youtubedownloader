import { useEffect, useState } from "react";
import { useLocation } from "react-router-dom";
import { Analytics } from "@vercel/analytics/react";
import { sanitizeAnalytics, analyticsAllowed } from "../analytics";
export function WebsiteAnalytics() {
  const location = useLocation();
  const [enabled, setEnabled] = useState(false);
  useEffect(() => {
    setEnabled(
      analyticsAllowed({
        production: import.meta.env.VITE_VERCEL_ANALYTICS === "true",
        origin: window.location.origin,
        siteOrigin: import.meta.env.VITE_SITE_URL,
        doNotTrack: navigator.doNotTrack,
        globalPrivacyControl: (
          navigator as Navigator & { globalPrivacyControl?: boolean }
        ).globalPrivacyControl,
      }),
    );
  }, []);
  return enabled ? (
    <Analytics
      mode="production"
      debug={false}
      scriptSrc="/_vercel/insights/script.js"
      beforeSend={sanitizeAnalytics}
      route={location.pathname}
      path={location.pathname}
    />
  ) : null;
}
