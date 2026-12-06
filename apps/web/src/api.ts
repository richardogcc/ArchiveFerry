export interface MountedVolume {
  name: string;
  path: string;
  available_bytes?: number | null;
}

export interface DefaultsResponse {
  home?: string;
  state_root: string;
  suggested_job: string;
  suggested_destination?: string;
  apple_photos_detected?: string | null;
  mounted_volumes: MountedVolume[];
}

export interface BrowseEntry {
  name: string;
  path: string;
  is_dir: boolean;
  bytes: number;
}

export interface BrowseResponse {
  current: string;
  parent: string | null;
  entries: BrowseEntry[];
}

export interface LiveProgress {
  phase: string;
  current_item: string;
  files_done: number;
  files_total: number;
  bytes_done: number;
  bytes_total: number;
  elapsed_seconds: number;
  bytes_per_sec: number;
  eta_seconds: number | null;
  logs: string[];
}

export interface ActiveTaskInfo {
  operation: "plan" | "migrate" | "verify" | "restore-batch" | string;
  state: "running" | "completed" | "error" | string;
  error?: string | null;
  result?: Record<string, unknown> | null;
  progress?: LiveProgress;
}

export interface JobStatusData {
  schema: number;
  engine: string;
  account: string;
  plan_ready: boolean;
  destination_available_bytes: number | null;
  space_sufficient: boolean | null;
  latest_event: string | null;
  counts: {
    entries: number;
    planned_files: number;
    source_bytes: number;
    verified_files: number;
    failed_files: number;
    unresolved_sidecars: number;
    zero_byte_media?: number;
    quarantined_entries?: number;
    photos?: number;
    videos?: number;
    albums?: number;
    sidecars?: number;
    physical_files: number;
    planned_output_bytes: number;
    shared_output_references: number;
    derivative_records?: number;
    verified_derivatives?: number;
  };
}

export interface JobStatusEnvelope {
  job: string;
  status: JobStatusData | null;
  active_task?: ActiveTaskInfo | null;
}

export interface PlanStartResponse {
  job: string;
  started?: boolean;
  status?: JobStatusData | null;
}

export interface ConflictItem {
  sidecar_id: number;
  path: string;
  relation: string | null;
  title: string | null;
  capture_epoch_utc: number | null;
  candidates: Array<{
    media_id: number;
    path: string;
    kind: string;
    bytes: number;
  }>;
}

export interface PlanRequest {
  job: string;
  destination: string;
  account: string;
  inputs: string[];
  consolidate_exact: boolean;
  quarantine_errors: boolean;
  template: string;
  source_kind: string;
  previous_job?: string;
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: {
      invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
    };
  }
}

export function isTauriDesktop(): boolean {
  return typeof window !== "undefined" && typeof window.__TAURI_INTERNALS__?.invoke === "function";
}

async function tauriInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const invoke = window.__TAURI_INTERNALS__?.invoke;
  if (!invoke) {
    throw new Error("Tauri runtime unavailable");
  }
  return (await invoke(cmd, args)) as T;
}

async function webFetch<T>(
  path: string,
  token: string,
  method: "GET" | "POST" = "GET",
  body?: unknown,
  expectText = false
): Promise<T> {
  const headers: Record<string, string> = {
    Authorization: `Bearer ${token}`
  };
  if (method === "POST") {
    headers["Content-Type"] = "application/json";
    headers["X-Requested-With"] = "ArchiveFerry";
  }
  const resp = await fetch(path, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined
  });
  if (!resp.ok) {
    let detail = `HTTP ${resp.status}`;
    try {
      const json = (await resp.json()) as { error?: string };
      if (json.error) detail = json.error;
    } catch {
      // ignore parse failure
    }
    throw new Error(detail);
  }
  if (expectText) {
    return (await resp.text()) as unknown as T;
  }
  return (await resp.json()) as T;
}

export const api = {
  defaults: (token: string) =>
    isTauriDesktop()
      ? tauriInvoke<DefaultsResponse>("cmd_defaults")
      : webFetch<DefaultsResponse>("/api/defaults", token),

  browse: (token: string, path?: string) =>
    webFetch<BrowseResponse>(
      `/api/browse${path ? `?path=${encodeURIComponent(path)}` : ""}`,
      token
    ),

  pickFiles: (prompt?: string) => tauriInvoke<string[]>("cmd_pick_files", { prompt }),

  pickFolder: (prompt?: string) => tauriInvoke<string | null>("cmd_pick_folder", { prompt }),

  openFolder: (path: string) => tauriInvoke<void>("cmd_open_folder", { path }),

  expandSource: (token: string, path: string) =>
    isTauriDesktop()
      ? tauriInvoke<{ expanded: boolean; paths: string[] }>("cmd_expand_source", { path })
      : webFetch<{ expanded: boolean; paths: string[] }>("/api/expand-source", token, "POST", {
          path
        }),

  deleteJob: (token: string, job: string) =>
    isTauriDesktop()
      ? tauriInvoke<{ deleted: boolean; job: string }>("cmd_delete_job", { job })
      : webFetch<{ deleted: boolean; job: string }>("/api/delete-job", token, "POST", { job }),

  doctor: (token: string) =>
    isTauriDesktop()
      ? tauriInvoke<Record<string, unknown>>("cmd_doctor")
      : webFetch<Record<string, unknown>>("/api/doctor", token),

  listJobs: (token: string) =>
    isTauriDesktop()
      ? tauriInvoke<{ jobs: JobStatusEnvelope[] }>("cmd_list_jobs")
      : webFetch<{ jobs: JobStatusEnvelope[] }>("/api/jobs", token),

  plan: (token: string, req: PlanRequest) =>
    isTauriDesktop()
      ? tauriInvoke<PlanStartResponse>("cmd_plan", { req })
      : webFetch<PlanStartResponse>("/api/plan", token, "POST", req),

  status: (token: string, job: string) =>
    isTauriDesktop()
      ? tauriInvoke<JobStatusEnvelope>("cmd_status", { job })
      : webFetch<JobStatusEnvelope>(`/api/status?job=${encodeURIComponent(job)}`, token),

  migrate: (
    token: string,
    body: {
      job: string;
      profile: string;
      continue_on_error: boolean;
      max_bandwidth_mbps?: number | null;
      fast_preflight?: boolean;
    }
  ) =>
    isTauriDesktop()
      ? tauriInvoke<{ started: boolean }>("cmd_migrate", body)
      : webFetch<{ started: boolean }>("/api/migrate", token, "POST", body),

  cancel: (token: string, job: string) =>
    isTauriDesktop()
      ? tauriInvoke<{ cancel_requested: boolean }>("cmd_cancel", { job })
      : webFetch<{ cancel_requested: boolean }>("/api/cancel", token, "POST", { job }),

  rebindDestination: (token: string, job: string) =>
    isTauriDesktop()
      ? tauriInvoke<JobStatusEnvelope>("cmd_rebind_destination", { job })
      : webFetch<JobStatusEnvelope>("/api/rebind", token, "POST", { job }),

  verify: (token: string, job: string) =>
    isTauriDesktop()
      ? tauriInvoke<{ started: boolean; job: string }>("cmd_verify", { job })
      : webFetch<{ started: boolean; job: string }>("/api/verify", token, "POST", { job }),

  conflicts: (token: string, job: string) =>
    isTauriDesktop()
      ? tauriInvoke<{ count: number; conflicts: ConflictItem[] }>("cmd_conflicts", { job })
      : webFetch<{ count: number; conflicts: ConflictItem[] }>(
          `/api/conflicts?job=${encodeURIComponent(job)}`,
          token
        ),

  resolve: (token: string, body: { job: string; sidecar: number; media: number }) =>
    isTauriDesktop()
      ? tauriInvoke<Record<string, unknown>>("cmd_resolve", body)
      : webFetch<Record<string, unknown>>("/api/resolve", token, "POST", body),

  report: (token: string, job: string, format: string, redact: boolean) =>
    isTauriDesktop()
      ? tauriInvoke<string>("cmd_report", { job, format, redact })
      : webFetch<string>(
          `/api/report?job=${encodeURIComponent(job)}&format=${encodeURIComponent(format)}&redact=${redact}`,
          token,
          "GET",
          undefined,
          true
        ),

  audit: (token: string, job: string) =>
    isTauriDesktop()
      ? tauriInvoke<string>("cmd_audit", { job })
      : webFetch<string>(`/api/audit?job=${encodeURIComponent(job)}`, token, "GET", undefined, true),

  dedup: (token: string, job: string) =>
    isTauriDesktop()
      ? tauriInvoke<Record<string, unknown>>("cmd_dedup", { job })
      : webFetch<Record<string, unknown>>(`/api/dedup?job=${encodeURIComponent(job)}`, token),

  exportAlbums: (token: string, job: string, mode: string) =>
    isTauriDesktop()
      ? tauriInvoke<Record<string, unknown>>("cmd_export_albums", { job, mode })
      : webFetch<Record<string, unknown>>("/api/export-albums", token, "POST", { job, mode }),

  restoreBatch: (token: string, job: string) =>
    isTauriDesktop()
      ? tauriInvoke<{ started: boolean; job: string }>("cmd_restore_batch", { job })
      : webFetch<{ started: boolean; job: string }>("/api/restore-batch", token, "POST", { job }),

  pushImmich: (
    token: string,
    body: { job: string; url: string; api_key: string; create_albums: boolean }
  ) =>
    isTauriDesktop()
      ? tauriInvoke<Record<string, unknown>>("cmd_push_immich", body)
      : webFetch<Record<string, unknown>>("/api/push-immich", token, "POST", body),

  pushSftp: (
    token: string,
    body: { job: string; host: string; port: number; remote_dir: string }
  ) =>
    isTauriDesktop()
      ? tauriInvoke<Record<string, unknown>>("cmd_push_sftp", body)
      : webFetch<Record<string, unknown>>("/api/push-sftp", token, "POST", body)
};
