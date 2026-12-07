import { useEffect, useRef, useState, type RefObject } from "react";
import { ApiError, api, followRun, type Progress, type Run, type RunStatus } from "./api.ts";
import { Link } from "./App.tsx";
import { navigate } from "./router.ts";
import { QUEUED_NOTE, clock, eta, fmt } from "./run.ts";
import { ErrorCard, when } from "./Scenarios.tsx";

export const TERMINAL: RunStatus[] = ["completed", "failed", "cancelled"];

const BADGE: Record<RunStatus, [label: string, bg: string, fg: string, icon: string]> = {
  pending: ["Pending", "#FFF4DB", "#7A4F00", "M12 6v6l4 2M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20z"],
  queued: ["Queued", "#FFF4DB", "#7A4F00", "M12 6v6l4 2M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20z"],
  running: ["Running", "#EAF1FD", "#174EAD", "M7 4v16l13-8z"],
  completed: ["Completed", "#E7F5EA", "#0B6B1F", "M5 12l5 5L20 7"],
  failed: ["Failed", "#FEF3F2", "#B42318", "M15 9l-6 6M9 9l6 6"],
  cancelled: ["Cancelled", "#EEF0F3", "#374151", "M8 12h8"],
};

export function Badge({ status }: { status: RunStatus }) {
  const [label, bg, fg, icon] = BADGE[status];
  return (
    <span className="badge" style={{ background: bg, color: fg }}>
      <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" aria-hidden="true">
        <path d={icon} />
      </svg>
      {label}
    </span>
  );
}

// Starts a run and opens its page. Returns the error text, or the new id if a nav guard kept us on this page.
export const startAndOpen = (r: Pick<Run, "scenarioId" | "scenarioVersion" | "seed" | "numPaths">) =>
  api.startRun({ scenarioId: r.scenarioId, scenarioVersion: r.scenarioVersion, seed: r.seed, numPaths: r.numPaths }).then(
    (run): { error?: string; stayed?: string } => {
      const to = `/runs/${encodeURIComponent(run.id)}`;
      navigate(to);
      return location.pathname === to ? {} : { stayed: run.id };
    },
    (e: unknown) => ({ error: e instanceof ApiError ? e.message : String(e) }),
  );

// One run: live progress over SSE, cancel, and the result hash (or the error) when it ends.
export function RunPage({ id, heading }: { id: string; heading: RefObject<HTMLHeadingElement | null> }) {
  const [run, setRun] = useState<Run>();
  const [err, setErr] = useState<ApiError>();
  const [retry, setRetry] = useState(0);
  const [progress, setProgress] = useState<Progress>();
  const [lost, setLost] = useState(0); // failed reconnect attempts since the live connection last worked
  const [now, setNow] = useState(Date.now);
  const [confirming, setConfirming] = useState(false);
  const [cancelMsg, setCancelMsg] = useState<string>();
  const [copied, setCopied] = useState<boolean>();
  const [rerun, setRerun] = useState<{ busy?: boolean; error?: string }>({});
  const cancelBtn = useRef<HTMLButtonElement>(null);
  const loaded = useRef(false);

  // Loads the run, then follows it live until it ends. EventSource retries a dropped connection itself, but
  // gives up on an HTTP error (e.g. a proxy's 502 while the API restarts), so then we start over after a pause.
  useEffect(() => {
    let live = true;
    let close: (() => void) | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const lose = (closed: boolean) => {
      setLost((n) => n + 1);
      if (closed) timer = setTimeout(() => setRetry((n) => n + 1), 3000);
    };
    setErr(undefined);
    api.run(id).then(
      (r) => {
        if (!live) return;
        loaded.current = true;
        setRun(r);
        if (TERMINAL.includes(r.status)) return setLost(0);
        close = followRun(id, {
          status: setRun,
          progress: setProgress,
          connection: (ok, closed) => (ok ? setLost(0) : lose(!!closed)),
        });
      },
      (e) => live && (loaded.current ? lose(true) : setErr(e)),
    );
    return () => {
      live = false;
      close?.();
      clearTimeout(timer);
    };
  }, [id, retry]);

  const active = run && !TERMINAL.includes(run.status);
  useEffect(() => {
    if (!active) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [active]);

  // The API sends no status event for pending -> running; progress events mean the engine is running it.
  const shown = run && (run.status === "pending" && progress ? "running" : run.status);
  const short = id.slice(0, 8);
  const head = (
    <>
      <nav aria-label="Breadcrumb">
        <ol className="crumb">
          <li>
            <Link href="/">Scenarios</Link>
          </li>
          {run && (
            <li>
              <Link href={`/scenarios/${encodeURIComponent(run.scenarioId)}`}>
                {run.scenarioId} v{run.scenarioVersion}
              </Link>
            </li>
          )}
          <li aria-current="page">Run {short}</li>
        </ol>
      </nav>
      <div className="title-row">
        <h1 ref={heading} tabIndex={-1}>
          Run <span className="mono run-id">{short}</span>
        </h1>
        {shown && <Badge status={shown} />}
      </div>
    </>
  );

  if (err)
    return (
      <>
        {head}
        {err.status === 404 ? (
          <p role="alert">
            No run with id “{id}”. <Link href="/">Go to scenarios</Link>
          </p>
        ) : (
          <ErrorCard what="this run" err={err} retry={() => setRetry(retry + 1)} />
        )}
      </>
    );
  if (!run)
    return (
      <>
        {head}
        <span className="sr-only" role="status">
          Loading run…
        </span>
        <div className="sk" style={{ height: 240 }} />
      </>
    );

  const st = shown!;
  const total = progress?.pathsTotal ?? run.numPaths;
  const done = st === "completed" ? total : (progress?.pathsCompleted ?? 0);
  const pct = Math.floor((done / total) * 100);
  const start = run.startedAt ? Date.parse(run.startedAt) : undefined;
  const elapsed = start === undefined ? undefined : (run.finishedAt ? Date.parse(run.finishedAt) : now) - start;
  const waiting = st === "pending" || st === "queued";
  const progText = waiting ? "Waiting for the engine…" : `${fmt(done)} of ${fmt(total)} (${pct}%)`;
  const liveText =
    st === "queued"
      ? QUEUED_NOTE
      : st === "completed"
      ? "Run completed"
      : st === "cancelled"
        ? `Stopped at ${fmt(done)} paths`
        : run.cancelRequestedAt
          ? "Cancelling…"
          : st === "running" && elapsed !== undefined
            ? (eta(done, total, elapsed) ?? "")
            : "";
  const back = (
    <Link className="btn" href={`/scenarios/${encodeURIComponent(run.scenarioId)}`}>
      Back to {run.scenarioId}
    </Link>
  );
  const again = (label: string, primary?: boolean) => (
    <button
      type="button"
      className={primary ? "btn primary" : "btn"}
      disabled={rerun.busy}
      onClick={async () => {
        setRerun({ busy: true });
        setRerun(await startAndOpen(run));
      }}
    >
      {rerun.busy ? "Starting…" : label}
    </button>
  );
  const rerunErr = rerun.error && (
    <p role="alert" className="err-text">
      The run did not start: {rerun.error}
    </p>
  );

  const doCancel = async () => {
    setConfirming(false);
    setCancelMsg(undefined);
    try {
      setRun(await api.cancelRun(id));
    } catch (e) {
      // 503: recorded, the API retries the engine; 409: it finished meanwhile. Either way, re-read the run.
      if (!(e instanceof ApiError && e.status === 409)) setCancelMsg(e instanceof ApiError ? e.message : String(e));
      await api.run(id).then(setRun, () => {});
    }
    // The cancel controls are gone now; keep keyboard focus on the page rather than <body>.
    heading.current?.focus();
  };
  const keep = () => {
    setConfirming(false);
    requestAnimationFrame(() => cancelBtn.current?.focus());
  };

  return (
    <>
      {head}

      {active && lost > 0 && (
        <div role="status" className="card notice">
          <WarnIcon />
          <p>
            Live progress connection lost. Reconnecting (attempt {lost})… The run continues on the engine; progress below may be
            behind.
          </p>
        </div>
      )}

      <section className="card run-card" aria-labelledby="prog-h">
        <dl className="meta">
          <div>
            <dt>Scenario</dt>
            <dd>
              {run.scenarioId} v{run.scenarioVersion}
            </dd>
          </div>
          <div>
            <dt>Seed</dt>
            <dd className="mono">{run.seed}</dd>
          </div>
          <div>
            <dt>Paths</dt>
            <dd className="mono">{fmt(run.numPaths)}</dd>
          </div>
          <div>
            <dt>Started</dt>
            <dd>{run.startedAt ? when(run.startedAt) : "Not yet"}</dd>
          </div>
          <div>
            <dt>Run ID</dt>
            <dd className="mono small">{run.id}</dd>
          </div>
        </dl>

        {/* The API stores no path count for a stopped run, so its bar shows only what this page saw live. */}
        {st !== "failed" && (st !== "cancelled" || progress) && (
          <div className="stack">
            <div className="row-between">
              <h2 id="prog-h" className="h-sm">
                Paths completed
              </h2>
              <span className="mono">{progText}</span>
            </div>
            {waiting ? (
              <div className="bar" role="progressbar" aria-labelledby="prog-h" aria-valuetext={st === "queued" ? QUEUED_NOTE : "Waiting for the engine to start"}>
                <div className="ind" />
              </div>
            ) : (
              <div
                className="bar"
                role="progressbar"
                aria-labelledby="prog-h"
                aria-valuemin={0}
                aria-valuemax={total}
                aria-valuenow={done}
                aria-valuetext={progText}
              >
                <div className={`fill ${st}`} style={{ width: pct + "%" }} />
              </div>
            )}
            <div className="row-between hint-row">
              <span>{st === "pending" ? "Queued" : elapsed !== undefined ? `Elapsed ${clock(elapsed)}` : ""}</span>
              <span aria-live="polite">{liveText}</span>
            </div>
          </div>
        )}

        {active && !run.cancelRequestedAt && (
          <div className="actions">
            {confirming ? (
              <div
                role="alertdialog"
                aria-labelledby="cc-h"
                aria-describedby="cc-d"
                className="confirm"
                onKeyDown={(e) => e.key === "Escape" && keep()}
              >
                <div className="confirm-text">
                  <strong id="cc-h">Cancel this run?</strong>{" "}
                  <span id="cc-d">Paths finished so far are not kept as results. You can start a new run with the same seed.</span>
                </div>
                <button type="button" className="btn" onClick={keep} autoFocus>
                  Keep running
                </button>
                <button type="button" className="btn danger" onClick={doCancel}>
                  Cancel run
                </button>
              </div>
            ) : (
              <button type="button" className="btn danger-o" ref={cancelBtn} onClick={() => setConfirming(true)}>
                <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                  <rect x="6" y="6" width="12" height="12" rx="1" />
                </svg>
                Cancel run
              </button>
            )}
          </div>
        )}
        {active && cancelMsg && (
          <p role="status" className="warn">
            <WarnIcon />
            {cancelMsg}
          </p>
        )}
      </section>

      {st === "completed" && (
        <section className="card run-card done" aria-labelledby="hash-h">
          <div className="stack tight">
            <h2 id="hash-h">Result hash</h2>
            <span className="hint">Same scenario version, seed, number of paths and engine version give the same hash.</span>
          </div>
          <div className="hash-row">
            <p className="hash">{run.resultHash}</p>
            <button
              type="button"
              className="btn"
              aria-label="Copy result hash"
              onClick={() => navigator.clipboard.writeText(run.resultHash ?? "").then(() => setCopied(true), () => setCopied(false))}
            >
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                <rect x="9" y="9" width="12" height="12" rx="2" />
                <path d="M5 15V5a2 2 0 0 1 2-2h10" />
              </svg>
              {copied ? "Copied" : copied === false ? "Copy failed" : "Copy"}
            </button>
          </div>
          <span role="status" className="sr-only">
            {copied ? "Result hash copied" : copied === false ? "Couldn’t copy; select the hash and copy it" : ""}
          </span>
          <div className="actions">
            <Link className="btn primary" href={`/runs/${encodeURIComponent(run.id)}/paths/0`}>
              View results
            </Link>
            {again(`Run again with seed ${run.seed}`)}
          </div>
          {rerunErr}
          <details className="fixed">
            <summary>Run details</summary>
            <dl className="meta light">
              <div>
                <dt>Engine version</dt>
                <dd className="mono">{run.engineVersion ?? "–"}</dd>
              </div>
              <div>
                <dt>Git SHA</dt>
                <dd className="mono">{run.gitSha ?? "–"}</dd>
              </div>
              <div>
                <dt>Scenario hash</dt>
                <dd className="mono small">{run.scenarioHash ?? "–"}</dd>
              </div>
              <div>
                <dt>Rows written</dt>
                <dd className="mono">{run.rowsWritten ? BigInt(run.rowsWritten).toLocaleString("en-US") : "–"}</dd>
              </div>
              <div>
                <dt>Finished</dt>
                <dd>{run.finishedAt ? when(run.finishedAt) : "–"}</dd>
              </div>
            </dl>
          </details>
        </section>
      )}

      {st === "failed" && (
        <section role="alert" className="card alert">
          <span className="alert-icon">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
              <circle cx="12" cy="12" r="10" />
              <path d="M15 9l-6 6M9 9l6 6" />
            </svg>
          </span>
          <div className="stack grow">
            <h2>The run failed</h2>
            <p>The engine reported this error:</p>
            <pre className="mono err-box">{run.error ?? "No error message was stored."}</pre>
            <div className="actions">
              {again("Try again with the same settings", true)}
              {back}
            </div>
            {rerunErr}
          </div>
        </section>
      )}

      {st === "cancelled" && (
        <section role="status" className="card alert neutral">
          <span className="alert-icon">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
              <circle cx="12" cy="12" r="10" />
              <path d="M8 12h8" />
            </svg>
          </span>
          <div className="stack grow">
            <h2>Run cancelled</h2>
            <p>Results are only available for completed runs.</p>
            <div className="actions">
              {again(`Start again with seed ${run.seed}`, true)}
              {back}
            </div>
            {rerunErr}
          </div>
        </section>
      )}
    </>
  );
}

export const WarnIcon = () => (
  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="#8A5A00" strokeWidth="2" aria-hidden="true">
    <path d="M12 3 2 21h20L12 3zM12 10v4M12 18h.01" />
  </svg>
);
