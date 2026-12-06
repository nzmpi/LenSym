import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import {
  Area,
  AreaChart,
  Bar,
  BarChart,
  CartesianGrid,
  LabelList,
  Line,
  LineChart,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { ApiError, api, type EventKind, type Liquidation, type Run, type Snapshot } from "./api.ts";
import { Link } from "./App.tsx";
import { navigate } from "./router.ts";
import { fmt } from "./run.ts";
import { Badge, WarnIcon } from "./Run.tsx";
import {
  DETAIL_PATHS,
  EMPTY_LOG,
  KINDS,
  METRICS,
  accountName,
  appendPage,
  assetName,
  count,
  describe,
  dur,
  hf,
  liquidatorName,
  price,
  ts,
  usd,
  wadNum,
  type Log,
  type Spec,
} from "./results.ts";
import { protocol } from "./scenarioForm.ts";
import { ErrorCard } from "./Scenarios.tsx";

const enc = encodeURIComponent;
const BLUE = "#257DE0";
const ORANGE = "#C2410C";
const RED = "#A8321A";
const GRID = "#EDEFF2";
const TICK = { fontSize: 12, fill: "#4B5563" };
const usdShort = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD", notation: "compact", maximumFractionDigits: 1 });
const priceShort = (v: number) => (v < 10 ? "$" + v.toFixed(4) : usdShort.format(v));

// Loads once per deps; `retry` loads again.
function useLoad<T>(load: () => Promise<T>, deps: unknown[]) {
  const [s, set] = useState<{ data?: T; err?: ApiError }>({});
  const [n, setN] = useState(0);
  useEffect(() => {
    let live = true;
    set({});
    load().then(
      (data) => live && set({ data }),
      (e) => live && set({ err: e instanceof ApiError ? e : new ApiError(0, String(e)) }),
    );
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, n]);
  return { ...s, retry: () => setN((x) => x + 1) };
}

// Results of one run: run-wide metrics, then charts or the event log of one path.
export function ResultsPage({
  id,
  path,
  tab,
  heading,
  onMount,
}: {
  id: string;
  path: number;
  tab: "charts" | "events";
  heading: RefObject<HTMLHeadingElement | null>;
  onMount?: () => void;
}) {
  // Lazy-loaded: App's focus effect can run before this heading exists, so App focuses it from here.
  useEffect(() => {
    onMount?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const run = useLoad(() => api.run(id), [id]);
  const r = run.data;
  // Only for names (assets, accounts, liquidators); the view works without it.
  const spec = useLoad(
    () => (r ? api.scenario(r.scenarioId, r.scenarioVersion).then((v) => v.spec as Spec) : Promise.resolve(undefined)),
    [r?.scenarioId, r?.scenarioVersion],
  ).data;

  const head = (
    <>
      <nav aria-label="Breadcrumb">
        <ol className="crumb">
          <li>
            <Link href="/">Scenarios</Link>
          </li>
          {r && (
            <li>
              <Link href={`/scenarios/${enc(r.scenarioId)}`}>
                {r.scenarioId} v{r.scenarioVersion}
              </Link>
            </li>
          )}
          <li>
            <Link href={`/runs/${enc(id)}`}>Run {id.slice(0, 8)}</Link>
          </li>
          <li aria-current="page">Results</li>
        </ol>
      </nav>
      <div className="stack">
        <div className="title-row">
          <h1 ref={heading} tabIndex={-1}>
            Results
          </h1>
          {r && <Badge status={r.status} />}
        </div>
        {r && (
          <p className="run-line">
            <span>
              {r.scenarioId} v{r.scenarioVersion}
            </span>
            {spec && <span>{protocol(spec)}</span>}
            <span>
              Seed <span className="mono">{r.seed}</span>
            </span>
            <span>
              <span className="mono">{fmt(r.numPaths)}</span> paths
            </span>
            {r.resultHash && (
              <span>
                Result hash{" "}
                <span className="mono" title={r.resultHash}>
                  {r.resultHash.slice(0, 8)}…{r.resultHash.slice(-8)}
                </span>
              </span>
            )}
          </p>
        )}
      </div>
    </>
  );

  if (run.err)
    return (
      <>
        {head}
        {run.err.status === 404 ? (
          <p role="alert">
            No run with id “{id}”. <Link href="/">Go to scenarios</Link>
          </p>
        ) : (
          <ErrorCard what="this run" err={run.err} retry={run.retry} />
        )}
      </>
    );
  if (!r)
    return (
      <>
        {head}
        <span className="sr-only" role="status">
          Loading results…
        </span>
        <div className="tiles">
          {[0, 1, 2, 3].map((i) => (
            <div key={i} className="tile sk" style={{ height: 88, border: 0 }} />
          ))}
        </div>
        <div className="sk" style={{ height: 340 }} />
        <div className="sk" style={{ height: 340 }} />
      </>
    );
  if (r.status !== "completed") {
    const active = r.status === "pending" || r.status === "running";
    return (
      <>
        {head}
        <section role="status" className="card empty">
          <ClockIcon />
          <h2>{active ? "Results appear when the run completes" : "This run has no results"}</h2>
          <p className="muted">This run is {r.status}. Results are only served for completed runs.</p>
          <Link className="btn" href={`/runs/${enc(id)}`}>
            {active ? "View progress" : "View run"}
          </Link>
        </section>
      </>
    );
  }

  return (
    <>
      {head}
      {tab === "charts" && <AllPaths run={r} />}
      <section aria-labelledby="path-h" className="stack gap16">
        <div className="path-head">
          <h2 id="path-h">One path</h2>
          <PathPicker run={r} path={path} tab={tab} />
        </div>
        <nav className="tabs" aria-label="Path views">
          <Link href={`/runs/${enc(id)}/paths/${path}`} aria-current={tab === "charts" ? "page" : undefined}>
            Charts
          </Link>
          <Link href={`/runs/${enc(id)}/paths/${path}/events`} aria-current={tab === "events" ? "page" : undefined}>
            Event log
          </Link>
        </nav>
        {tab === "charts" ? (
          <PathCharts key={path} run={r} path={path} spec={spec} />
        ) : (
          <EventLog key={path} run={r} path={path} spec={spec} />
        )}
      </section>
    </>
  );
}

function AllPaths({ run }: { run: Run }) {
  const ms = run.metrics ?? [];
  const m = (name: string) => ms.find((x) => x.name === name);
  const deficit = m("deficit_usd");
  const tile = (label: string, name: string, q: "min" | "p50" | "p99") => {
    const x = m(name);
    return (
      x && (
        <div className="tile" key={label}>
          <span className="lbl">{label}</span>
          <span className="v">{METRICS[name][1](x[q])}</span>
          <span className="lbl mono">
            {name} {q}
          </span>
        </div>
      )
    );
  };
  const Q = ["min", "p50", "p90", "p95", "p99", "max"] as const;
  const qName = (q: string) => (q === "min" ? "Min" : q === "max" ? "Max" : q.toUpperCase());
  const bars = deficit
    ? Q.map((q) => ({ q: qName(q), v: wadNum(deficit[q]), full: usd(deficit[q]), short: ["p50", "p99", "max"].includes(q) ? usdShort.format(wadNum(deficit[q])) : "" }))
    : [];

  return (
    <section aria-labelledby="all-h" className="stack gap16">
      <h2 id="all-h">Across all {fmt(run.numPaths)} paths</h2>
      {ms.length === 0 ? (
        <p className="muted">No metrics are stored for this run.</p>
      ) : (
        <>
          <div className="tiles">
            {tile("Bad debt, median path", "deficit_usd", "p50")}
            {tile("Bad debt, 99th percentile", "deficit_usd", "p99")}
            {tile("Liquidations, median path", "liquidations", "p50")}
            {tile("Lowest health factor, worst path", "min_hf", "min")}
          </div>
          <div className="card stack gap16">
            <div>
              <h3>Bad debt per path, quantiles (USD)</h3>
              <span className="lbl mono">deficit_usd</span>
            </div>
            {deficit && (
              <Chart height={220} label={"Bar chart of bad debt quantiles: " + bars.map((b) => `${b.q} ${b.full}`).join(", ")}>
                <BarChart data={bars} margin={{ top: 20, right: 8, left: 8, bottom: 0 }} accessibilityLayer={false}>
                  <CartesianGrid vertical={false} stroke={GRID} />
                  <XAxis dataKey="q" tick={TICK} />
                  <YAxis tick={TICK} tickFormatter={(v: number) => usdShort.format(v)} width={64} />
                  <Tooltip cursor={{ fill: "#F0F2F5" }} content={({ active, payload }) => active && payload?.[0] ? <Tip>{payload[0].payload.q}: {payload[0].payload.full}</Tip> : null} />
                  <Bar dataKey="v" fill={BLUE} radius={[4, 4, 0, 0]} isAnimationActive={false} minPointSize={2}>
                    <LabelList dataKey="short" position="top" style={{ fontSize: 12, fontWeight: 600, fill: "#14171F" }} />
                  </Bar>
                </BarChart>
              </Chart>
            )}
            <details>
              <summary>All metrics as a table</summary>
              <div className="scroll" style={{ marginTop: 12 }}>
                <table className="num">
                  <caption className="sr-only">Quantiles across paths of end-of-path metrics</caption>
                  <thead>
                    <tr>
                      <th scope="col">Metric</th>
                      {Q.map((q) => (
                        <th scope="col" key={q}>
                          {qName(q)}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {ms.map((x) => {
                      const [label, f] = METRICS[x.name] ?? [x.name, count];
                      return (
                        <tr key={x.name}>
                          <th scope="row">
                            {label} <span className="mono lbl">{x.name}</span>
                          </th>
                          {Q.map((q) => (
                            <td key={q}>{f(x[q])}</td>
                          ))}
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            </details>
          </div>
        </>
      )}
    </section>
  );
}

function PathPicker({ run, path, tab }: { run: Run; path: number; tab: "charts" | "events" }) {
  const [draft, setDraft] = useState(String(path));
  useEffect(() => setDraft(String(path)), [path]);
  const max = run.numPaths - 1;
  const n = /^\d{1,10}$/.test(draft) ? Number(draft) : NaN;
  const bad = !(n >= 0 && n <= max);
  const go = (p: number) => p !== path && navigate(`/runs/${enc(run.id)}/paths/${p}${tab === "events" ? "/events" : ""}`);
  const desc = [bad ? "path-err" : "", run.numPaths > DETAIL_PATHS ? "path-hint" : ""].filter(Boolean).join(" ");
  return (
    <form
      className="picker"
      onSubmit={(e) => {
        e.preventDefault();
        if (!bad) go(n);
      }}
    >
      <div className="field">
        <label htmlFor="path">
          Path <span className="unit">(0 to {fmt(max)})</span>
        </label>
        <div className="input-row">
          <input
            id="path"
            className="mono"
            inputMode="numeric"
            value={draft}
            aria-invalid={bad}
            aria-describedby={desc || undefined}
            onChange={(e) => setDraft(e.target.value.trim())}
            onBlur={() => !bad && go(n)}
          />
          <button type="button" className="btn" aria-label="Previous path" aria-disabled={path <= 0} onClick={() => path > 0 && go(path - 1)}>
            <Chevron d="M15 6l-6 6 6 6" />
          </button>
          <button type="button" className="btn" aria-label="Next path" aria-disabled={path >= max} onClick={() => path < max && go(path + 1)}>
            <Chevron d="M9 6l6 6-6 6" />
          </button>
        </div>
        {bad && (
          <span id="path-err" className="err">
            Enter a whole number from 0 to {fmt(max)}.
          </span>
        )}
        {run.numPaths > DETAIL_PATHS && (
          <span id="path-hint" className="hint">
            Charts and event log are stored for paths 0 to {fmt(DETAIL_PATHS - 1)}.
          </span>
        )}
      </div>
    </form>
  );
}

// The API's 404 for a path (no stored detail, or outside the run) as a notice; anything else as an error card.
function DetailError({ err, retry, path }: { err: ApiError; retry: () => void; path: number }) {
  return err.status === 404 ? (
    <div role="status" className="card notice">
      <WarnIcon />
      <p>
        No stored detail for path {fmt(path)}: {err.message}.
      </p>
    </div>
  ) : (
    <ErrorCard what={`path ${path}`} err={err} retry={retry} />
  );
}

function PathCharts({ run, path, spec }: { run: Run; path: number; spec?: Spec }) {
  const d = useLoad(() => Promise.all([api.timeseries(run.id, path), api.liquidations(run.id, path)]), [run.id, path]);
  if (d.err) return <DetailError err={d.err} retry={d.retry} path={path} />;
  if (!d.data)
    return (
      <>
        <span className="sr-only" role="status">
          Loading path {path}…
        </span>
        <div className="sk" style={{ height: 340 }} />
        <div className="sk" style={{ height: 340 }} />
      </>
    );
  const [snaps, liqs] = d.data;
  const last = snaps.length ? Number(snaps[snaps.length - 1].time_ms) / 3.6e6 : 0;
  const H = spec?.horizonMs ? Number(spec.horizonMs) / 3.6e6 : last;
  const step = H <= 12 ? 1 : H <= 48 ? 4 : Math.ceil(H / 6);
  const x = { ticks: Array.from({ length: Math.floor(H / step) + 1 }, (_, i) => i * step), domain: [0, H] as [number, number] };
  return (
    <>
      <PriceCard snaps={snaps} spec={spec} x={x} />
      <HfCard snaps={snaps} x={x} />
      <LiqCard liqs={liqs} spec={spec} x={x} />
    </>
  );
}

type XScale = { ticks: number[]; domain: [number, number] };
const xAxis = (x: XScale) => (
  <XAxis type="number" dataKey="h" domain={x.domain} ticks={x.ticks} tick={TICK} tickFormatter={(h: number) => `${h} h`} allowDataOverflow />
);
const hours = (ms: string) => Number(ms) / 3.6e6;

function Chart({ height, label, children }: { height: number; label: string; children: ReactNode }) {
  return (
    <div role="img" aria-label={label} style={{ height }}>
      <ResponsiveContainer width="100%" height="100%">
        {children as never}
      </ResponsiveContainer>
    </div>
  );
}

const Tip = ({ children }: { children: ReactNode }) => <div className="tip">{children}</div>;

// A <details> whose table is rendered only once opened (a path has up to 10,000 snapshots).
function LazyTable({ summary, children }: { summary: string; children: () => ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <details onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{summary}</summary>
      {open && (
        <div className="scroll" style={{ marginTop: 12, maxHeight: 280 }}>
          {children()}
        </div>
      )}
    </details>
  );
}

function Seg<T extends string | number>({ label, value, options, set }: { label: string; value: T; options: [T, string][]; set: (v: T) => void }) {
  return (
    <div className="seg" role="group" aria-label={label}>
      {options.map(([v, text]) => (
        <button key={v} type="button" aria-pressed={v === value} onClick={() => set(v)}>
          {text}
        </button>
      ))}
    </div>
  );
}

function PriceCard({ snaps, spec, x }: { snaps: Snapshot[]; spec?: Spec; x: XScale }) {
  const [a, setA] = useState(0);
  const nAssets = snaps[0]?.prices.length ?? 0;
  const name = assetName(spec, a);
  const rows = snaps.map((s) => {
    const p = s.prices[a];
    return { h: hours(s.time_ms), t: s.time_ms, tp: wadNum(p.true_price), op: wadNum(p.on_chain_price), err: Number(p.error_bps), p };
  });
  const maxErr = rows.reduce((m, r) => Math.max(m, Math.abs(r.err)), 0);
  const tip = ({ active, payload }: { active?: boolean; payload?: readonly { payload?: unknown }[] }) => {
    const r = active && (payload?.[0]?.payload as (typeof rows)[number] | undefined);
    return r ? (
      <Tip>
        <strong>{ts(r.t)}</strong>
        <br />
        True {price(r.p.true_price)}
        <br />
        Oracle {price(r.p.on_chain_price)}
        <br />
        Error {fmtBps(r.p.error_bps)} bps · stale {dur(r.p.staleness_ms)}
      </Tip>
    ) : null;
  };
  if (!nAssets) return null;
  return (
    <div className="card stack gap12">
      <div className="chart-h">
        <h3>{name} price: true vs oracle (USD)</h3>
        {nAssets > 1 && <Seg label="Asset" value={a} options={snaps[0].prices.map((_, i) => [i, assetName(spec, i)])} set={setA} />}
      </div>
      <ul className="leg">
        <li>
          <LineKey color={BLUE} />
          True price
        </li>
        <li>
          <LineKey color={ORANGE} dash />
          Oracle price on chain
        </li>
      </ul>
      <Chart height={260} label={`${name} true price and on-chain oracle price over simulated time. The table below has exact values.`}>
        <LineChart data={rows} margin={{ top: 8, right: 16, left: 8, bottom: 0 }} accessibilityLayer={false}>
          <CartesianGrid vertical={false} stroke={GRID} />
          {xAxis(x)}
          <YAxis tick={TICK} domain={["auto", "auto"]} tickFormatter={priceShort} width={72} />
          <Tooltip content={tip} />
          <Line dataKey="tp" stroke={BLUE} strokeWidth={2} dot={false} isAnimationActive={false} />
          <Line dataKey="op" type="stepAfter" stroke={ORANGE} strokeWidth={2} strokeDasharray="6 4" dot={false} isAnimationActive={false} />
        </LineChart>
      </Chart>
      <h4 className="h4">Oracle error (bps)</h4>
      <Chart height={120} label={`Oracle error in basis points over time; largest error ${fmt(maxErr)} bps`}>
        <LineChart data={rows} margin={{ top: 4, right: 16, left: 8, bottom: 0 }} accessibilityLayer={false}>
          <CartesianGrid vertical={false} stroke={GRID} />
          {xAxis(x)}
          <YAxis tick={TICK} width={72} tickFormatter={(v: number) => fmt(v)} />
          <Tooltip content={tip} />
          <Line dataKey="err" stroke={BLUE} strokeWidth={2} dot={false} isAnimationActive={false} />
        </LineChart>
      </Chart>
      <div className="hint" style={{ textAlign: "center" }}>
        Simulated time (hours)
      </div>
      <LazyTable summary="Show price data as a table">
        {() => (
          <table className="num">
            <caption className="sr-only">{name} prices at each snapshot</caption>
            <thead>
              <tr>
                <th scope="col">Time</th>
                <th scope="col">True price</th>
                <th scope="col">Oracle price</th>
                <th scope="col">Error (bps)</th>
                <th scope="col">Staleness</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => (
                <tr key={r.t}>
                  <td className="mono">{ts(r.t)}</td>
                  <td>{price(r.p.true_price)}</td>
                  <td>{price(r.p.on_chain_price)}</td>
                  <td>{fmtBps(r.p.error_bps)}</td>
                  <td>{dur(r.p.staleness_ms)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </LazyTable>
    </div>
  );
}

const fmtBps = (s: string) => (Number(s) > 0 ? "+" : "") + count(s);

const BUCKETS = ["< 1.00", "1.00–1.05", "1.05–1.10", "1.10–1.25", "1.25–1.50", "1.50–2.00", "≥ 2.00"];
const BUCKET_COLORS = ["#A8321A", "#D9542B", "#F0956A", "#ABABAB", "#84B9F3", "#2370CD", "#0E3D7E"];

function HfCard({ snaps, x }: { snaps: Snapshot[]; x: XScale }) {
  const [by, setBy] = useState<"acc" | "debt">("acc");
  const val = (b: Snapshot["hf_buckets"][number]) => (by === "acc" ? fmt(b.accounts) : usd(b.debt_usd));
  const rows = snaps.map((s) => {
    const r: Record<string, number | Snapshot> = { h: hours(s.time_ms), s };
    s.hf_buckets.forEach((b, i) => (r["b" + i] = by === "acc" ? b.accounts : wadNum(b.debt_usd)));
    return r;
  });
  return (
    <div className="card stack gap12">
      <div className="chart-h">
        <h3>Health factor distribution ({by === "acc" ? "accounts" : "debt, USD"})</h3>
        <Seg label="Measure" value={by} options={[["acc", "Accounts"], ["debt", "Debt (USD)"]]} set={setBy} />
      </div>
      <ul className="leg" aria-label="Health factor buckets">
        {BUCKETS.map((b, i) => (
          <li key={b}>
            <svg width="12" height="12" aria-hidden="true">
              <rect width="12" height="12" rx="2" fill={BUCKET_COLORS[i]} />
            </svg>
            {b}
          </li>
        ))}
      </ul>
      <Chart height={240} label="Stacked areas of borrowers by health factor bucket at each snapshot. The table below has exact values.">
        <AreaChart data={rows} margin={{ top: 8, right: 16, left: 8, bottom: 0 }} accessibilityLayer={false}>
          <CartesianGrid vertical={false} stroke={GRID} />
          {xAxis(x)}
          <YAxis tick={TICK} width={72} allowDecimals={false} tickFormatter={(v: number) => (by === "acc" ? fmt(v) : usdShort.format(v))} />
          <Tooltip
            cursor={{ fill: "#F0F2F5" }}
            content={({ active, payload }) => {
              const s = active && (payload?.[0]?.payload as { s: Snapshot } | undefined)?.s;
              return s ? (
                <Tip>
                  <strong>{ts(s.time_ms)}</strong>
                  {s.hf_buckets.map((b, i) => (b.accounts ? <div key={i}>{BUCKETS[i]}: {val(b)}</div> : null))}
                </Tip>
              ) : null;
            }}
          />
          {BUCKETS.map((_, i) => (
            <Area
              key={i}
              dataKey={"b" + i}
              stackId="hf"
              type="stepAfter"
              stroke="none"
              fill={BUCKET_COLORS[i]}
              fillOpacity={1}
              activeDot={false}
              isAnimationActive={false}
            />
          ))}
        </AreaChart>
      </Chart>
      <p className="lbl">Buckets are the engine’s fixed edges; accounts with no debt are not counted.</p>
      <LazyTable summary="Show health factor data as a table">
        {() => (
          <table className="num">
            <caption className="sr-only">Accounts by health factor bucket at each snapshot</caption>
            <thead>
              <tr>
                <th scope="col">Time</th>
                {BUCKETS.map((b) => (
                  <th scope="col" key={b}>
                    {b}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {snaps.map((s) => (
                <tr key={s.time_ms}>
                  <td className="mono">{ts(s.time_ms)}</td>
                  {s.hf_buckets.map((b, i) => (
                    <td key={i}>{val(b)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </LazyTable>
    </div>
  );
}

// A 6 px bar centred on its time: on a numeric time axis Recharts sizes bars by the smallest gap, which can be 0.
const tick = (p: { x?: number; y?: number; width?: number; height?: number; fill?: string }) => (
  <rect x={(p.x ?? 0) + (p.width ?? 0) / 2 - 3} y={p.y} width={6} height={p.height} fill={p.fill} />
);

function LiqCard({ liqs, spec, x }: { liqs: Liquidation[]; spec?: Spec; x: XScale }) {
  // One bar per time: liquidations in the same tick stack.
  const byTime = new Map<string, { h: number; ok: number; bad: number }>();
  for (const l of liqs) {
    const r = byTime.get(l.time_ms) ?? { h: hours(l.time_ms), ok: 0, bad: 0 };
    r[l.bad_debt ? "bad" : "ok"] += wadNum(l.debt_repaid_usd);
    byTime.set(l.time_ms, r);
  }
  return (
    <div className="card stack gap12">
      <h3>Liquidations ({fmt(liqs.length)})</h3>
      {liqs.length === 0 ? (
        <p className="muted">No liquidations on this path.</p>
      ) : (
        <>
          <ul className="leg">
            <li>
              <BoxKey color={BLUE} />
              Debt repaid (USD)
            </li>
            <li>
              <BoxKey color={RED} />
              Left bad debt
            </li>
          </ul>
          <Chart height={180} label="Debt repaid by liquidations over time; details in the table below.">
            <BarChart data={[...byTime.values()]} margin={{ top: 8, right: 16, left: 8, bottom: 0 }} accessibilityLayer={false}>
              <CartesianGrid vertical={false} stroke={GRID} />
              {xAxis(x)}
              <YAxis tick={TICK} width={72} tickFormatter={(v: number) => usdShort.format(v)} />
              <Bar dataKey="ok" stackId="l" fill={BLUE} shape={tick} isAnimationActive={false} />
              <Bar dataKey="bad" stackId="l" fill={RED} shape={tick} isAnimationActive={false} />
            </BarChart>
          </Chart>
          <div className="scroll" style={{ maxHeight: 360 }}>
            <table className="num">
              <caption className="sr-only">Liquidations on this path</caption>
              <thead>
                <tr>
                  <th scope="col">Time</th>
                  <th scope="col" className="l">
                    Liquidator
                  </th>
                  <th scope="col" className="l">
                    Borrower
                  </th>
                  <th scope="col">Debt repaid</th>
                  <th scope="col">Collateral seized</th>
                  <th scope="col">Bad debt</th>
                </tr>
              </thead>
              <tbody>
                {liqs.map((l, i) => (
                  <tr key={i}>
                    <td className="mono">{ts(l.time_ms)}</td>
                    <td className="l">{liquidatorName(spec, l.liquidator)}</td>
                    <td className="l">{accountName(spec, l.borrower)}</td>
                    <td>{usd(l.debt_repaid_usd)}</td>
                    <td>{usd(l.collateral_seized_usd)}</td>
                    <td>{l.bad_debt ? "Yes" : "No"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
    </div>
  );
}

const PAGE = 100;
const KIND_STYLE: Partial<Record<EventKind, [bg: string, fg: string]>> = {
  liquidationAttempt: ["#FDE8DE", "#8A2A12"],
  oracleArrival: ["#EAF1FD", "#174EAD"],
  priceStep: ["#F3F4F6", "#374151"],
  takeSnapshot: ["#F3F4F6", "#374151"],
};
const KIND_LABEL = Object.fromEntries(KINDS) as Record<EventKind, string>;

function EventLog({ run, path, spec }: { run: Run; path: number; spec?: Spec }) {
  // Price steps and snapshots are most of the log; hidden by default.
  const [off, setOff] = useState<Set<EventKind>>(() => new Set(["priceStep", "takeSnapshot"]));
  const [log, setLog] = useState<Log>(EMPTY_LOG);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<ApiError>();
  const on = KINDS.map(([k]) => k).filter((k) => !off.has(k));
  const key = on.join();
  const current = useRef(key);
  current.current = key;

  const load = (from: Log) => {
    const k = key;
    const after = from.next;
    if (after === null || on.length === 0) return;
    setBusy(true);
    setErr(undefined);
    api
      .events(run.id, path, { afterSeq: after >= 0 ? after : undefined, limit: PAGE, kinds: on.length < KINDS.length ? on : undefined })
      .then(
        (p) => current.current === k && setLog((l) => appendPage(l, p, after)),
        (e) => current.current === k && setErr(e instanceof ApiError ? e : new ApiError(0, String(e))),
      )
      .finally(() => current.current === k && setBusy(false));
  };
  useEffect(() => {
    setLog(EMPTY_LOG);
    setBusy(false);
    setErr(undefined);
    load(EMPTY_LOG);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  const hidden = KINDS.filter(([k]) => off.has(k)).map(([, l]) => l);
  const ev = log.events;
  const empty = on.length === 0 || (!busy && !err && log.next === null && ev.length === 0);
  const showAll = () => setOff(new Set());

  return (
    <>
      <fieldset className="stack">
        <legend className="small-legend">Event types</legend>
        <div className="chips">
          {KINDS.map(([k, label]) => (
            <label className="chip" key={k}>
              <input
                type="checkbox"
                checked={!off.has(k)}
                onChange={() => {
                  const s = new Set(off);
                  if (s.has(k)) s.delete(k);
                  else s.add(k);
                  setOff(s);
                }}
              />
              {label}
            </label>
          ))}
        </div>
        <div className="actions small">
          <span role="status">{hidden.length ? "Hiding: " + hidden.join(", ") : "Showing all types"}</span>
          <button type="button" className="btn ghost" onClick={showAll} disabled={hidden.length === 0}>
            Show all types
          </button>
        </div>
      </fieldset>

      {err && ev.length === 0 ? (
        <DetailError err={err} retry={() => load(log)} path={path} />
      ) : empty ? (
        <section className="card empty">
          <FilterIcon />
          <h3>No events of the selected types on path {fmt(path)}</h3>
          <p className="muted">Liquidation attempts and withdrawals only happen on some paths. Try another path or show all event types.</p>
          {hidden.length > 0 && (
            <button type="button" className="btn" onClick={showAll}>
              Show all types
            </button>
          )}
        </section>
      ) : (
        <>
          <div className="scroll" style={{ maxHeight: 760 }} aria-busy={busy}>
            <table className="log">
              <caption className="sr-only">Event log of path {path}, in order</caption>
              <thead>
                <tr>
                  <th scope="col" className="seq">
                    Seq
                  </th>
                  <th scope="col">Time</th>
                  <th scope="col">Type</th>
                  <th scope="col">Details</th>
                </tr>
              </thead>
              <tbody>
                {ev.map((e) => {
                  const d = describe(e.event, spec);
                  const [bg, fg] = KIND_STYLE[d.kind] ?? ["#EEF0F3", "#374151"];
                  return (
                    <tr key={e.seq}>
                      <td className="seq mono">{fmt(e.seq)}</td>
                      <td className="mono nowrap">{ts(e.time_ms)}</td>
                      <td>
                        <span className="kind" style={{ background: bg, color: fg }}>
                          {KIND_LABEL[d.kind]}
                        </span>
                      </td>
                      <td className="detail">{d.detail}</td>
                    </tr>
                  );
                })}
                {busy &&
                  [0, 1].map((i) => (
                    <tr key={"sk" + i} aria-hidden="true">
                      <td>
                        <div className="sk line" style={{ width: 48, marginLeft: "auto" }} />
                      </td>
                      <td>
                        <div className="sk line" style={{ width: 96 }} />
                      </td>
                      <td>
                        <div className="sk line" style={{ width: 110 }} />
                      </td>
                      <td>
                        <div className="sk line" style={{ width: "50%" }} />
                      </td>
                    </tr>
                  ))}
              </tbody>
            </table>
          </div>
          {err && (
            <div role="alert" className="confirm">
              <span className="confirm-text">Couldn’t load more events ({err.message}). Loaded rows are kept.</span>
              <button type="button" className="btn" onClick={() => load(log)}>
                Retry
              </button>
            </div>
          )}
          <div className="row-between center">
            <span className="hint-row" role="status">
              {ev.length
                ? `${fmt(ev.length)} events shown, seq ${fmt(ev[0].seq)} to ${fmt(ev[ev.length - 1].seq)}. ${log.next === null ? "That is all of them." : "More available."}`
                : busy
                  ? "Loading events…"
                  : ""}
            </span>
            {log.next !== null && (
              <button type="button" className="btn" onClick={() => load(log)} disabled={busy || ev.length === 0}>
                {busy ? "Loading…" : "Load more events"}
              </button>
            )}
          </div>
        </>
      )}
    </>
  );
}

const Chevron = ({ d }: { d: string }) => (
  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" aria-hidden="true">
    <path d={d} />
  </svg>
);
const ClockIcon = () => (
  <svg width="40" height="40" viewBox="0 0 24 24" fill="none" stroke="#4B5563" strokeWidth="1.5" aria-hidden="true">
    <circle cx="12" cy="12" r="10" />
    <path d="M12 6v6l4 2" />
  </svg>
);
const FilterIcon = () => (
  <svg width="40" height="40" viewBox="0 0 24 24" fill="none" stroke="#4B5563" strokeWidth="1.5" aria-hidden="true">
    <path d="M3 5h18l-7 8v6l-4-2v-4z" />
  </svg>
);
const LineKey = ({ color, dash }: { color: string; dash?: boolean }) => (
  <svg width="24" height="10" aria-hidden="true">
    <line x1="0" y1="5" x2="24" y2="5" stroke={color} strokeWidth="2" strokeDasharray={dash ? "5 3" : undefined} />
  </svg>
);
const BoxKey = ({ color }: { color: string }) => (
  <svg width="12" height="12" aria-hidden="true">
    <rect width="12" height="12" rx="2" fill={color} />
  </svg>
);
