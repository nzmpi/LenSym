// Typed client for the LenSym API (api/src). Money and other U256 values stay decimal strings:
// never parse them as JS numbers for display.

export const API_BASE = "/api";

export class ApiError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

// Throws ApiError with the API's `error` text (or the HTTP status) on a non-2xx reply, and status 0 when unreachable.
export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  let res: Response;
  try {
    res = await fetch(API_BASE + path, init);
  } catch {
    throw new ApiError(0, "Can't reach the LenSym API");
  }
  const body = await res.json().catch(() => undefined);
  if (!res.ok) throw new ApiError(res.status, body?.error ?? `HTTP ${res.status}`);
  return body as T;
}

const post = <T>(path: string, body?: unknown) =>
  request<T>(path, {
    method: "POST",
    headers: body === undefined ? undefined : { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });

const enc = encodeURIComponent;

export type Health = { postgres: "ok" | "error"; clickhouse: "ok" | "error"; engine: "ok" | "error" };
export type ScenarioSummary = { name: string; latestVersion: number; createdAt: string };
// `spec` is ProtoJSON of lensym.v1.Scenario (proto/lensym/v1/scenario.proto).
export type ScenarioVersion = { name: string; version: number; spec: Record<string, unknown>; createdAt: string };
export type RunStatus = "pending" | "running" | "completed" | "failed" | "cancelled";
export type MetricQuantiles = { name: string; min: string; p50: string; p90: string; p95: string; p99: string; max: string };
export type Run = {
  id: string;
  scenarioId: string;
  scenarioVersion: number;
  seed: string;
  numPaths: number;
  status: RunStatus;
  engineVersion: string | null;
  gitSha: string | null;
  scenarioHash: string | null;
  resultHash: string | null;
  rowsWritten: string | null;
  metrics: MetricQuantiles[] | null;
  error: string | null;
  createdAt: string;
  startedAt: string | null;
  cancelRequestedAt: string | null;
  finishedAt: string | null;
};
export type StartRun = { scenarioId: string; scenarioVersion?: number; seed: string; numPaths: number };
export type Progress = { pathsCompleted: number; pathsTotal: number };
// One snapshot row of path_timeseries (infra/clickhouse/initdb/001_tables.sql); UInt256 values are strings.
// shortcut: array element shapes are typed when the Results view first reads them.
export type Snapshot = {
  time_ms: string;
  reserves: unknown[];
  prices: unknown[];
  hf_buckets: unknown[];
  liquidatable_debt_usd: string;
  min_hf: string;
};
export type LogEvent = { seq: number; time_ms: string; event: Record<string, unknown> };
export type EventPage = { events: LogEvent[]; nextAfterSeq: number | null };
// shortcut: shape assumed from the M7 design until the liquidations endpoint lands; adjust to the API PR.
export type Liquidation = Record<string, unknown>;

export const api = {
  health: () => request<Health>("/health"),
  scenarios: () => request<ScenarioSummary[]>("/scenarios"),
  scenario: (name: string, version?: number) =>
    request<ScenarioVersion>(version === undefined ? `/scenarios/${enc(name)}` : `/scenarios/${enc(name)}/versions/${version}`),
  createVersion: (name: string, spec: unknown) => post<{ name: string; version: number }>(`/scenarios/${enc(name)}/versions`, spec),
  runs: () => request<Run[]>("/runs"),
  startRun: (body: StartRun) => post<Run>("/runs", body),
  run: (id: string) => request<Run>(`/runs/${enc(id)}`),
  cancelRun: (id: string) => post<Run>(`/runs/${enc(id)}/cancel`),
  metrics: (id: string) => request<MetricQuantiles[]>(`/runs/${enc(id)}/metrics`),
  timeseries: (id: string, path: number) => request<Snapshot[]>(`/runs/${enc(id)}/paths/${path}/timeseries`),
  events: (id: string, path: number, q: { afterSeq?: number; limit?: number; kinds?: string[] } = {}) => {
    const p = new URLSearchParams();
    if (q.afterSeq !== undefined) p.set("afterSeq", String(q.afterSeq));
    if (q.limit !== undefined) p.set("limit", String(q.limit));
    if (q.kinds?.length) p.set("kinds", q.kinds.join(","));
    const qs = p.toString();
    return request<EventPage>(`/runs/${enc(id)}/paths/${path}/events${qs ? "?" + qs : ""}`);
  },
  liquidations: (id: string, path: number) => request<Liquidation[]>(`/runs/${enc(id)}/paths/${path}/liquidations`),
};

// Follows a run over SSE: `status` events carry the run, `progress` events the path count. EventSource
// reconnects by itself; we close once the run is terminal, as the API asks. Returns a close function.
export function followRun(
  id: string,
  on: { status: (run: Run) => void; progress: (p: Progress) => void; connection?: (open: boolean) => void },
) {
  const es = new EventSource(`${API_BASE}/runs/${enc(id)}/events`);
  es.addEventListener("status", (e) => {
    const run = JSON.parse((e as MessageEvent).data) as Run;
    on.status(run);
    if (run.status === "completed" || run.status === "failed" || run.status === "cancelled") es.close();
  });
  es.addEventListener("progress", (e) => on.progress(JSON.parse((e as MessageEvent).data) as Progress));
  es.onopen = () => on.connection?.(true);
  es.onerror = () => on.connection?.(false);
  return () => es.close();
}
