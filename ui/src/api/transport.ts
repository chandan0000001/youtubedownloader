import { displayPath } from "../utils/format";
import type {
  ApplyUpdateResp,
  AppSettings,
  AuthStatus,
  DependencyReport,
  DiagnosticsInfo,
  DownloadRequest,
  HealthInfo,
  HistoryEntry,
  InspectResult,
  InspectWithStorage,
  InstagramAuthStatus,
  JobRecord,
  StoragePreflight,
  UpdateCheckInfo,
} from "../types";

let csrfToken = "";

export function setCsrfToken(token: string | null | undefined): void {
  csrfToken = token || "";
}

export class UnauthorizedError extends Error {
  constructor(message = "Authentication required") {
    super(message);
  }
}

async function httpJson<T>(path: string, init?: RequestInit): Promise<T> {
  const method = (init?.method || "GET").toUpperCase();
  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    ...(init?.headers as Record<string, string> | undefined),
  };
  if (csrfToken && ["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
    headers["X-ProTube-Csrf"] = csrfToken;
  }

  const resp = await fetch(path, {
    ...init,
    headers,
    credentials: "same-origin",
  });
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
    throw new Error(displayPath(msg));
  }
  return resp.json() as Promise<T>;
}

export async function getHealth(): Promise<HealthInfo> {
  return httpJson<HealthInfo>("/api/health");
}

export async function checkForUpdate(force = false): Promise<UpdateCheckInfo> {
  return httpJson<UpdateCheckInfo>(force ? "/api/update?force=true" : "/api/update");
}

export async function skipUpdate(identity: string | null): Promise<void> {
  await httpJson<{ ok: boolean }>("/api/update/skip", {
    method: "POST",
    body: JSON.stringify({ identity }),
  });
}

export async function applyUpdate(): Promise<ApplyUpdateResp> {
  return httpJson<ApplyUpdateResp>("/api/update/apply", {
    method: "POST",
    body: JSON.stringify({}),
  });
}

export async function getAuthStatus(): Promise<AuthStatus> {
  const status = await httpJson<AuthStatus>("/api/auth/status");
  if (status.csrf_token) {
    setCsrfToken(status.csrf_token);
  }
  return status;
}

export async function pairDevice(pairingCode: string): Promise<void> {
  const res = await httpJson<{ authenticated: boolean; csrf_token: string }>(
    "/api/auth/pair",
    {
      method: "POST",
      body: JSON.stringify({ pairing_code: pairingCode }),
    }
  );
  setCsrfToken(res.csrf_token);
}

export async function logoutSession(): Promise<void> {
  await httpJson("/api/auth/logout", { method: "POST" });
  setCsrfToken("");
}

export async function revokeAllSessions(): Promise<void> {
  await httpJson("/api/auth/revoke-all", { method: "POST" });
  setCsrfToken("");
}

export async function inspectInput(
  input: string,
  forcePlaylist: boolean,
  signal?: AbortSignal
): Promise<InspectResult> {
  return httpJson<InspectResult>("/api/inspect", {
    method: "POST",
    body: JSON.stringify({ input, force_playlist: forcePlaylist }),
    signal,
  });
}

export async function prepareInput(
  input: string,
  forcePlaylist: boolean,
  signal?: AbortSignal
): Promise<InspectWithStorage> {
  return httpJson<InspectWithStorage>("/api/inspect/prepare", {
    method: "POST",
    body: JSON.stringify({ input, force_playlist: forcePlaylist }),
    signal,
  });
}

export async function estimateStorage(
  request: DownloadRequest,
  inspect?: InspectResult | null,
  signal?: AbortSignal
): Promise<StoragePreflight> {
  return httpJson<StoragePreflight>("/api/storage/estimate", {
    method: "POST",
    body: JSON.stringify({ request, inspect: inspect ?? null }),
    signal,
  });
}

export async function getDiagnostics(): Promise<DiagnosticsInfo> {
  return httpJson<DiagnosticsInfo>("/api/diagnostics");
}

export async function getDependencies(): Promise<DependencyReport> {
  return httpJson<DependencyReport>("/api/dependencies");
}

export async function recheckDependencies(): Promise<DependencyReport> {
  return httpJson<DependencyReport>("/api/dependencies/recheck", {
    method: "POST",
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

export async function retryJob(id: string): Promise<JobRecord> {
  return httpJson<JobRecord>(`/api/jobs/${encodeURIComponent(id)}/retry`, {
    method: "POST",
  });
}

export async function getInstagramAuth(): Promise<InstagramAuthStatus> {
  return httpJson<InstagramAuthStatus>("/api/instagram/auth");
}

export async function setInstagramAuth(payload: {
  source: string;
  file_path?: string;
  cookie_content?: string;
}): Promise<InstagramAuthStatus> {
  return httpJson<InstagramAuthStatus>("/api/instagram/auth", {
    method: "POST",
    body: JSON.stringify(payload),
  });
}

export async function clearInstagramAuth(): Promise<InstagramAuthStatus> {
  return httpJson<InstagramAuthStatus>("/api/instagram/auth", {
    method: "DELETE",
  });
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
  return `/api/jobs/${encodeURIComponent(jobId)}/file`;
}

export function subscribeJobEvents(
  onJob: (job: JobRecord) => void,
  onUnauthorized?: () => void
): () => void {
  const es = new EventSource("/api/events", { withCredentials: true });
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
    fetch("/api/auth/status", { credentials: "same-origin" })
      .then((r) => r.json())
      .then((st: AuthStatus) => {
        if (st.auth_required && !st.authenticated && onUnauthorized) {
          es.close();
          onUnauthorized();
        }
      })
      .catch(() => {});
  };
  return () => es.close();
}

export function restartApplication(signal?:AbortSignal): Promise<{ok:boolean}> {
  return httpJson("/api/lifecycle/restart",{method:"POST",signal});
}

export function getLifecycleStatus(signal?:AbortSignal): Promise<{version:string;restart_required:boolean;installed_version?:string|null}> {return httpJson("/api/lifecycle/status",{signal});}
