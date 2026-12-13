import { useEffect, useState } from "react";
import { Eye } from "lucide-react";
export function TotalViews() {
  const [total, setTotal] = useState<number | null>(null);
  useEffect(() => {
    const controller = new AbortController();
    const timeout = window.setTimeout(() => controller.abort(), 5000);
    void fetch("/api/views", { signal: controller.signal, credentials: "omit" })
      .then(async (response) => {
        if (
          !response.ok ||
          !response.headers.get("content-type")?.includes("application/json")
        )
          return;
        const data = await response.json();
        if (
          !controller.signal.aborted &&
          ["available", "stale"].includes(data.status) &&
          Number.isSafeInteger(data.total) &&
          data.total >= 0
        )
          setTotal(data.total);
      })
      .catch(() => {
        /* Missing analytics never blocks the page or invents a count. */
      })
      .finally(() => window.clearTimeout(timeout));
    return () => {
      window.clearTimeout(timeout);
      controller.abort();
    };
  }, []);
  return (
    <span
      className="total-views"
      role="status"
      title={
        total === null
          ? "The recorded total is temporarily unavailable. No count is invented."
          : "Total recorded website page views since analytics was enabled. Repeat views count; this is not a count of people. Updated periodically."
      }
      aria-label={
        total === null
          ? "Total website views unavailable. No count is invented."
          : `Total website views: ${total.toLocaleString("en-US")}. Repeat views count; this is not a count of people.`
      }
    >
      <Eye size={15} />
      <span>Total views</span>
      <strong>{total === null ? "—" : total.toLocaleString("en-US")}</strong>
    </span>
  );
}
