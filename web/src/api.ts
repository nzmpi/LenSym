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
export type RunStatus = "pending" | "queued" | "running" | "completed" | "failed" | "cancelled";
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
// One snapshot row of path_timeseries (infra/clickhouse/initdb/001_tables.sql); 64-bit and U256 values are strings.
// Reserves are token units / ray; prices and USD are wad; arrays are per asset, hf_buckets per engine HF bucket.
export type Snapshot = {
  time_ms: string;
  reserves: Record<string, string>[];
  prices: { true_price: string; on_chain_price: string; error_bps: string; staleness_ms: string }[];
  hf_buckets: { accounts: number; debt_usd: string }[];
  liquidatable_debt_usd: string;
  min_hf: string;
};
// Event oneof case names, as in the decoded JSON and the events `kinds` filter.
export type EventKind =
  | "priceStep"
  | "heartbeat"
  | "oracleArrival"
  | "withdraw"
  | "liquidationAttempt"
  | "sendCapital"
  | "capitalArrival"
  | "takeSnapshot";
export type LogEvent = { seq: number; time_ms: string; event: Record<string, unknown> };
export type EventPage = { events: LogEvent[]; nextAfterSeq: number | null };
// One row of liquidations (infra/clickhouse/initdb/001_tables.sql); UInt64/UInt256 values are strings.
export type Liquidation = {
  time_ms: string;
  liquidator: number;
  borrower: number;
  collateral: number;
  debt: number;
  debt_repaid: string;
  collateral_seized: string;
  protocol_fee: string;
  bad_debt: boolean;
  debt_repaid_usd: string;
  collateral_seized_usd: string;
};

// "?a=1&b=2" from the defined values, or "".
const query = (q: Record<string, string | number | undefined>) => {
  const qs = new URLSearchParams(
    Object.entries(q).flatMap(([k, v]) => (v === undefined ? [] : [[k, String(v)]])),
  ).toString();
  return qs ? "?" + qs : "";
};

export const api = {
  health: () => request<Health>("/health"),
  scenarios: () => request<ScenarioSummary[]>("/scenarios"),
  scenario: (name: string, version?: number) =>
    request<ScenarioVersion>(version === undefined ? `/scenarios/${enc(name)}` : `/scenarios/${enc(name)}/versions/${version}`),
  createVersion: (name: string, spec: unknown) => post<{ name: string; version: number }>(`/scenarios/${enc(name)}/versions`, spec),
  // Newest first; pass the last page's nextBefore as `before` for the next page.
  runs: (q: { limit?: number; before?: string; status?: RunStatus; scenario_id?: string } = {}) =>
    request<{ runs: Run[]; nextBefore: string | null }>(`/runs${query(q)}`),
  startRun: (body: StartRun) => post<Run>("/runs", body),
  run: (id: string) => request<Run>(`/runs/${enc(id)}`),
  cancelRun: (id: string) => post<Run>(`/runs/${enc(id)}/cancel`),
  metrics: (id: string) => request<MetricQuantiles[]>(`/runs/${enc(id)}/metrics`),
  timeseries: (id: string, path: number) => request<Snapshot[]>(`/runs/${enc(id)}/paths/${path}/timeseries`),
  events: (id: string, path: number, q: { afterSeq?: number; limit?: number; kinds?: EventKind[] } = {}) =>
    request<EventPage>(
      `/runs/${enc(id)}/paths/${path}/events${query({ afterSeq: q.afterSeq, limit: q.limit, kinds: q.kinds?.length ? q.kinds.join(",") : undefined })}`,
    ),
  liquidations: (id: string, path: number) => request<Liquidation[]>(`/runs/${enc(id)}/paths/${path}/liquidations`),
};

// Follows a run over SSE: `status` events carry the run, `progress` events the path count. EventSource
// reconnects by itself; we close once the run is terminal, as the API asks. `connection(false, true)` means
// it stopped for good (e.g. 404 for an unknown run) and will not reconnect. Returns a close function.
export function followRun(
  id: string,
  on: { status: (run: Run) => void; progress: (p: Progress) => void; connection?: (open: boolean, closed?: boolean) => void },
) {
  const es = new EventSource(`${API_BASE}/runs/${enc(id)}/events`);
  es.addEventListener("status", (e) => {
    const run = JSON.parse((e as MessageEvent).data) as Run;
    on.status(run);
    if (run.status === "completed" || run.status === "failed" || run.status === "cancelled") es.close();
  });
  es.addEventListener("progress", (e) => on.progress(JSON.parse((e as MessageEvent).data) as Progress));
  es.onopen = () => on.connection?.(true);
  es.onerror = () => on.connection?.(false, es.readyState === EventSource.CLOSED);
  return () => es.close();
}
