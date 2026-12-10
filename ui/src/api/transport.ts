import type {
  AppSettings,
  DownloadRequest,
  HealthInfo,
  HistoryEntry,
  InspectResult,
  JobRecord,
} from "../types";

const PIN_KEY = "mediahub_lan_pin";

export function getStoredPin(): string {
  return sessionStorage.getItem(PIN_KEY) || "";
}

export function setStoredPin(pin: string): void {
  if (pin) {
    sessionStorage.setItem(PIN_KEY, pin);
  } else {
    sessionStorage.removeItem(PIN_KEY);
  }
}

export class UnauthorizedError extends Error {
  constructor() {
    super("PIN required or invalid");
  }
}

async function httpJson<T>(path: string, init?: RequestInit): Promise<T> {
  const pin = getStoredPin();
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    ...(init?.headers as Record<string, string> | undefined),
  };
  if (pin) {
    headers["X-MediaHub-Pin"] = pin;
  }

  const resp = await fetch(path, { ...init, headers });
  if (resp.status === 401) {
    throw new UnauthorizedError();
  }
  if (!resp.ok) {
    let msg = `HTTP ${resp.status}`;
    try {
      const data = await resp.json();
      if (data?.error) msg = data.error;
    } catch {
      const txt = await resp.text().catch(() => "");
      if (txt) msg = txt;
    }
    throw new Error(msg);
  }
  return resp.json() as Promise<T>;
}

export async function getHealth(): Promise<HealthInfo> {
  return httpJson<HealthInfo>("/api/health");
}

export async function verifyPin(pin: string): Promise<boolean> {
  setStoredPin(pin);
  try {
    await httpJson<AppSettings>("/api/settings");
    return true;
  } catch {
    setStoredPin("");
    return false;
  }
}

export async function inspectInput(
  input: string,
  forcePlaylist: boolean
): Promise<InspectResult> {
  return httpJson<InspectResult>("/api/inspect", {
    method: "POST",
    body: JSON.stringify({ input, force_playlist: forcePlaylist }),
  });
}

export async function enqueueJob(request: DownloadRequest): Promise<JobRecord> {
  return httpJson<JobRecord>("/api/jobs", {
    method: "POST",
    body: JSON.stringify(request),
  });
}

export async function listJobs(): Promise<JobRecord[]> {
  return httpJson<JobRecord[]>("/api/jobs");
}

export async function cancelJob(id: string): Promise<boolean> {
  const res = await httpJson<{ cancelled: boolean }>(`/api/jobs/${id}`, {
    method: "DELETE",
  });
  return res.cancelled;
}

export async function getSettings(): Promise<AppSettings> {
  return httpJson<AppSettings>("/api/settings");
}

export async function saveSettings(settings: AppSettings): Promise<AppSettings> {
  return httpJson<AppSettings>("/api/settings", {
    method: "PUT",
    body: JSON.stringify(settings),
  });
}

export async function getHistory(): Promise<HistoryEntry[]> {
  return httpJson<HistoryEntry[]>("/api/history");
}

export async function clearHistory(): Promise<void> {
  await httpJson("/api/history", { method: "DELETE" });
}

export function getJobDownloadUrl(jobId: string): string {
  const pin = getStoredPin();
  return pin
    ? `/api/jobs/${encodeURIComponent(jobId)}/file?pin=${encodeURIComponent(pin)}`
    : `/api/jobs/${encodeURIComponent(jobId)}/file`;
}

export function subscribeJobEvents(
  onJob: (job: JobRecord) => void,
  onUnauthorized?: () => void
): () => void {
  const pin = getStoredPin();
  const url = pin
    ? `/api/events?pin=${encodeURIComponent(pin)}`
    : "/api/events";
  const es = new EventSource(url);
  es.onmessage = (ev) => {
    try {
      const parsed = JSON.parse(ev.data) as { job: JobRecord };
      if (parsed?.job) {
        onJob(parsed.job);
      }
    } catch {
      // ignore parse errors
    }
  };
  es.onerror = () => {
    fetch(url)
      .then((r) => {
        if (r.status === 401 && onUnauthorized) {
          es.close();
          onUnauthorized();
        }
      })
      .catch(() => {});
  };
  return () => es.close();
}
