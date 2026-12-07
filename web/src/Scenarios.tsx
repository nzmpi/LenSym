import { useEffect, useMemo, useState, type FormEvent, type Ref } from "react";
import { ApiError, api, type Run, type ScenarioSummary, type ScenarioVersion } from "./api.ts";
import { Link } from "./App.tsx";
import { Badge, WarnIcon, startAndOpen } from "./Run.tsx";
import { MAX_PATHS, fmt, parsePaths, randomSeed, seedOk } from "./run.ts";
import { setNavGuard } from "./router.ts";
import { applyEdits, changes, display, fixedParts, protocol, sections } from "./scenarioForm.ts";

const ErrIcon = ({ size = 14 }: { size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" aria-hidden="true">
    <circle cx="12" cy="12" r="10" />
    <path d="M12 7v6M12 17h.01" />
  </svg>
);

const DISCARD = "Discard your unsaved parameter changes?";
export const when = (iso: string) => new Date(iso).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

export function ErrorCard({ what, err, retry }: { what: string; err: ApiError; retry: () => void }) {
  // 0: no answer; 502/504: the dev or deploy proxy got none from the API.
  const down = err.status === 0 || err.status === 502 || err.status === 504;
  return (
    <div role="alert" className="card alert">
      <span className="alert-icon">
        <ErrIcon size={24} />
      </span>
      <div className="stack">
        <h2>{down ? "Can’t reach the LenSym API" : `Couldn’t load ${what}`}</h2>
        <p>
          {what === "scenarios" ? "GET /scenarios" : "Loading"} failed: {err.message}.
          {down && (
            <>
              {" "}Check that the <span className="mono">api</span> service is running (<span className="mono">docker compose ps</span>),
              then retry.
            </>
          )}
        </p>
        <div>
          <button className="btn" type="button" onClick={retry}>
            Retry
          </button>
        </div>
      </div>
    </div>
  );
}

// Scenario list (left) and the selected scenario's parameter form. `name` comes from the URL; none = the first.
export function Scenarios({ name, heading }: { name?: string; heading: Ref<HTMLHeadingElement> }) {
  const [list, setList] = useState<ScenarioSummary[]>();
  const [err, setErr] = useState<ApiError>();
  const [reload, setReload] = useState(0);
  const [protos, setProtos] = useState<Record<string, string>>({});
  const key = (s: ScenarioSummary) => `${s.name}@${s.latestVersion}`;

  // shortcut: the list has no spec, so fetch each scenario's latest to read its protocol; add a summary field if the list grows.
  useEffect(() => {
    let live = true;
    list?.forEach((s) =>
      api.scenario(s.name, s.latestVersion).then(
        (d) => live && setProtos((p) => ({ ...p, [key(s)]: protocol(d.spec) })),
        () => {},
      ),
    );
    return () => {
      live = false;
    };
  }, [list]);

  useEffect(() => {
    let live = true;
    setErr(undefined);
    api.scenarios().then(
      (l) => live && setList(l),
      (e) => live && setErr(e),
    );
    return () => {
      live = false;
    };
  }, [reload]);

  if (err || !list || list.length === 0)
    return (
      <>
        <h1 ref={heading} tabIndex={-1}>
          Scenarios
        </h1>
        {err ? (
          <ErrorCard what="scenarios" err={err} retry={() => (setList(undefined), setReload(reload + 1))} />
        ) : !list ? (
          <div className="scn-page" aria-busy="true">
            <span className="sr-only" role="status">Loading scenarios…</span>
            <div className="card scn-list">
              <div className="sk" style={{ height: 20, width: "50%" }} />
              <div className="sk" style={{ height: 52 }} />
              <div className="sk" style={{ height: 52 }} />
              <div className="sk" style={{ height: 52 }} />
            </div>
            <div className="scn-main">
              <div className="sk" style={{ height: 180 }} />
              <div className="sk" style={{ height: 420 }} />
            </div>
          </div>
        ) : (
          <section className="card empty" aria-labelledby="empty-h">
            <svg width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="#4B5563" strokeWidth="1.5" aria-hidden="true">
              <path d="M3 7h18M3 12h18M3 17h10" />
            </svg>
            <h2 id="empty-h">No scenarios yet</h2>
            <p className="muted">
              The API seeds the four bundled scenarios (price-crash, delayed-oracle, bridge-outage, morpho-price-crash) when it starts. If this list is
              empty, the seed step failed: check the API logs with <span className="mono">docker compose logs api</span>.
            </p>
            <button className="btn" type="button" onClick={() => (setList(undefined), setReload(reload + 1))}>
              Reload list
            </button>
          </section>
        )}
      </>
    );

  const cur = name ?? list[0].name;
  return (
    <div className="scn-page">
      <nav aria-labelledby="scn-h" className="card scn-list">
        <h2 id="scn-h">Scenarios</h2>
        {list.map((s) => (
          <Link
            key={s.name}
            href={`/scenarios/${encodeURIComponent(s.name)}`}
            className="scn"
            aria-current={s.name === cur ? "page" : undefined}
          >
            <span className="scn-name">{s.name}</span>
            <span className="hint">
              {protos[key(s)] ? `${protos[key(s)]} · ` : ""}v{s.latestVersion} · created {when(s.createdAt)}
            </span>
          </Link>
        ))}
      </nav>
      <Editor
        key={cur}
        name={cur}
        latest={list.find((s) => s.name === cur)?.latestVersion}
        heading={heading}
        onSaved={() => api.scenarios().then(setList, () => {})}
      />
    </div>
  );
}

function Editor(props: {
  name: string;
  latest?: number;
  heading: Ref<HTMLHeadingElement>;
  onSaved: () => void;
}) {
  const { name, heading } = props;
  const [version, setVersion] = useState<number>(); // undefined = latest
  const [data, setData] = useState<ScenarioVersion>();
  const [err, setErr] = useState<ApiError>();
  const [retry, setRetry] = useState(0);
  const [edits, setEdits] = useState<Record<string, string>>({});
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [saving, setSaving] = useState(false);
  const [msg, setMsg] = useState<{ text: string; error?: boolean }>();

  useEffect(() => {
    let live = true;
    setErr(undefined);
    api.scenario(name, version).then(
      (d) => live && setData(d),
      (e) => live && setErr(e),
    );
    return () => {
      live = false;
    };
  }, [name, version, retry]);

  const secs = useMemo(() => (data ? sections(data.spec) : []), [data]);
  const fields = secs.flatMap((s) => s.fields);
  const changed = data ? changes(data.spec, fields, edits) : [];
  const result = data ? applyEdits(data.spec, fields, edits) : undefined;
  const errors = result && "errors" in result ? result.errors : {};
  const hasErrors = Object.keys(errors).length > 0;
  const shown = Object.keys(errors).some((k) => touched[k]); // errors the user can see
  const latest = Math.max(props.latest ?? 0, data?.version ?? 0);
  const next = latest + 1;

  // Unsaved edits: ask before any in-app navigation, and let the browser warn on reload or close.
  const dirty = changed.length > 0;
  useEffect(() => {
    if (!dirty) return;
    const unload = (e: BeforeUnloadEvent) => e.preventDefault();
    setNavGuard(() => confirm(DISCARD));
    addEventListener("beforeunload", unload);
    return () => {
      setNavGuard(undefined);
      removeEventListener("beforeunload", unload);
    };
  }, [dirty]);

  if (err && err.status === 404)
    return (
      <div className="scn-main">
        <h1 ref={heading} tabIndex={-1}>
          {name}
        </h1>
        <p role="alert">
          No scenario or version named “{name}”{version ? ` v${version}` : ""}. <Link href="/">Go to scenarios</Link>
        </p>
      </div>
    );
  if (err)
    return (
      <div className="scn-main">
        <ErrorCard what={name} err={err} retry={() => setRetry(retry + 1)} />
      </div>
    );
  if (!data)
    return (
      <div className="scn-main" aria-busy="true">
        {/* Same wrappers as the loaded view, so React keeps this h1 (and its focus) when the data arrives. */}
        <div className="stack">
          <div className="title-row">
            <h1 ref={heading} tabIndex={-1}>
              {name}
            </h1>
          </div>
        </div>
        <span className="sr-only" role="status">Loading {name}…</span>
        <div className="sk" style={{ height: 180 }} />
        <div className="sk" style={{ height: 420 }} />
      </div>
    );

  const pickVersion = (v: number) => {
    if (dirty && !confirm(DISCARD)) return;
    setEdits({});
    setTouched({});
    setMsg(undefined);
    setVersion(v);
  };

  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (!result || !("spec" in result) || !changed.length || saving) return;
    setSaving(true);
    try {
      const r = await api.createVersion(name, result.spec);
      setEdits({});
      setTouched({});
      setVersion(r.version);
      setMsg({ text: `Saved ${name} v${r.version}.` });
      props.onSaved();
    } catch (e) {
      const m = e instanceof ApiError ? e.message : String(e);
      setMsg({ text: e instanceof ApiError && e.status === 400 ? `The API rejected this version: ${m}` : `Not saved: ${m}`, error: true });
    } finally {
      setSaving(false);
    }
  };

  const status = msg
    ? msg.text
    : shown
      ? "Fix the highlighted fields to save."
      : changed.length
        ? `${changed.length} unsaved change${changed.length > 1 ? "s" : ""}`
        : "No changes";

  return (
    <div className="scn-main">
      <div className="stack">
        <div className="title-row">
          <h1 ref={heading} tabIndex={-1}>
            {name}
          </h1>
          <div className="field inline">
            <label htmlFor="ver">Version</label>
            <select id="ver" value={data.version} onChange={(e) => pickVersion(Number(e.target.value))}>
              {Array.from({ length: latest }, (_, i) => latest - i).map((v) => (
                <option key={v} value={v}>
                  v{v}
                  {v === latest ? " (latest)" : ""}
                </option>
              ))}
            </select>
          </div>
        </div>
        <span className="hint">Protocol: {protocol(data.spec)}</span>
        {data.spec.description ? <p className="desc">{String(data.spec.description)}</p> : null}
      </div>

      <section className="card stack run-card" aria-labelledby="run-h">
        <div className="row-between">
          <h2 id="run-h">Run</h2>
          <span className="hint">
            Runs {name} v{data.version} (saved version)
          </span>
        </div>
        <Launcher name={name} version={data.version} />
        {changed.length > 0 && (
          <p className="warn">
            <WarnIcon />
            You have unsaved parameter changes. This run uses saved v{data.version}; save as v{next} first to run your changes.
          </p>
        )}
        <RecentRuns name={name} />
      </section>

      <form className="card params" aria-labelledby="par-h" onSubmit={save} noValidate>
        <div className="stack tight">
          <h2 id="par-h">Parameters</h2>
          <span className="hint">Editing never changes v{data.version}. Saving creates a new version.</span>
        </div>

        {secs.map((s) => (
          <fieldset key={s.title}>
            <legend>{s.title}</legend>
            <div className="grid">
              {s.fields.map((f) => {
                const id = "f-" + f.key.replace(/\W/g, "-");
                const error = touched[f.key] ? errors[f.key] : undefined;
                return (
                  <div className="field" key={f.key}>
                    <label htmlFor={id}>
                      {f.label} <span className="unit">({f.unit})</span>
                    </label>
                    <input
                      id={id}
                      className="mono"
                      inputMode={f.kind === "swad" ? "text" : "decimal"}
                      value={edits[f.key] ?? display(data.spec, f)}
                      onChange={(e) => {
                        setEdits({ ...edits, [f.key]: e.target.value });
                        setMsg(undefined);
                      }}
                      onBlur={() => setTouched({ ...touched, [f.key]: true })}
                      aria-invalid={error ? true : undefined}
                      aria-describedby={error ? id + "-e" : undefined}
                    />
                    <span aria-live="polite">
                      {error && (
                        <span className="err" id={id + "-e"}>
                          <ErrIcon />
                          {error}
                        </span>
                      )}
                    </span>
                  </div>
                );
              })}
            </div>
          </fieldset>
        ))}

        <details className="fixed">
          <summary>Not editable in this form</summary>
          <ul className="ro">
            {fixedParts(data.spec).map((p) => (
              <li key={p}>{p}</li>
            ))}
          </ul>
        </details>

        <div className="savebar">
          <span role="status" className={msg?.error ? "save-msg err-text" : "save-msg"}>
            {status}
          </span>
          <button
            type="button"
            className="btn ghost"
            disabled={!changed.length || saving}
            onClick={() => {
              setEdits({});
              setTouched({});
              setMsg(undefined);
            }}
          >
            Discard
          </button>
          <button type="submit" className="btn primary" disabled={!changed.length || hasErrors || saving}>
            {saving ? "Saving…" : `Save as v${next}`}
          </button>
        </div>
      </form>
    </div>
  );
}

// Seed and path count for a run of the saved version shown; starting opens the run's page.
function Launcher({ name, version }: { name: string; version: number }) {
  const [seed, setSeed] = useState("42");
  const [paths, setPaths] = useState("10000");
  const [busy, setBusy] = useState(false);
  const [res, setRes] = useState<{ error?: string; stayed?: string }>({});
  const sOk = seedOk(seed);
  const numPaths = parsePaths(paths.trim());

  const start = async (e: FormEvent) => {
    e.preventDefault();
    if (!sOk || numPaths === undefined || busy) return;
    setBusy(true);
    setRes({});
    setRes(await startAndOpen({ scenarioId: name, scenarioVersion: version, seed, numPaths }));
    setBusy(false);
  };

  return (
    <form className="launcher" onSubmit={start} noValidate aria-labelledby="run-h">
      <div className="field seed">
        <label htmlFor="seed">Seed</label>
        <div className="input-row">
          <input
            id="seed"
            className="mono"
            inputMode="numeric"
            value={seed}
            onChange={(e) => setSeed(e.target.value.trim())}
            aria-invalid={!sOk || undefined}
            aria-describedby="seed-h"
          />
          <button type="button" className="btn" onClick={() => setSeed(randomSeed())} aria-label="Pick a random seed">
            <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
              <path d="M16 3h5v5M4 20 21 3M21 16v5h-5M15 15l6 6M4 4l5 5" />
            </svg>
            Random
          </button>
        </div>
        {sOk ? (
          <span className="hint" id="seed-h">
            Whole number, 0 to 18446744073709551615. Same seed, same result hash.
          </span>
        ) : (
          <span className="err" id="seed-h">
            <ErrIcon />
            Seed must be a whole number from 0 to 18446744073709551615.
          </span>
        )}
      </div>
      <div className="field paths">
        <label htmlFor="paths">Number of paths</label>
        <input
          id="paths"
          className="mono"
          inputMode="numeric"
          value={paths}
          onChange={(e) => setPaths(e.target.value)}
          aria-invalid={numPaths === undefined || undefined}
          aria-describedby="paths-h"
        />
        {numPaths !== undefined ? (
          <span className="hint" id="paths-h">
            1 to {fmt(MAX_PATHS)}
          </span>
        ) : (
          <span className="err" id="paths-h">
            <ErrIcon />
            Enter a whole number from 1 to {fmt(MAX_PATHS)}.
          </span>
        )}
      </div>
      <div className="launch">
        <button type="submit" className="btn primary" disabled={!sOk || numPaths === undefined || busy}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
            <path d="M7 4v16l13-8z" />
          </svg>
          {busy ? "Starting…" : "Start run"}
        </button>
      </div>
      {res.error && (
        <p role="alert" className="err-text launch-err">
          The run did not start: {res.error}
        </p>
      )}
      {res.stayed && (
        <p role="status" className="launch-err">
          Run started. <Link href={`/runs/${encodeURIComponent(res.stayed)}`}>Open run {res.stayed.slice(0, 8)}</Link>
        </p>
      )}
    </form>
  );
}

// The scenario's latest runs, newest first, each linking to its run page.
// shortcut: first page (10) only, loaded once; add paging or polling if people need the whole history here.
function RecentRuns({ name }: { name: string }) {
  const [runs, setRuns] = useState<Run[]>();
  const [err, setErr] = useState<string>();
  useEffect(() => {
    let live = true;
    api.runs({ scenario_id: name, limit: 10 }).then(
      (r) => live && setRuns(r.runs),
      (e) => live && setErr(e instanceof ApiError ? e.message : String(e)),
    );
    return () => {
      live = false;
    };
  }, [name]);

  return (
    <div className="recent stack">
      <h3 id="recent-h">Recent runs</h3>
      {err ? (
        <p className="err-text">Couldn’t load runs: {err}</p>
      ) : !runs ? (
        <p className="hint" role="status">
          Loading runs…
        </p>
      ) : runs.length === 0 ? (
        <p className="hint">No runs of {name} yet.</p>
      ) : (
        <ul className="runs" aria-labelledby="recent-h">
          {runs.map((r) => (
            <li key={r.id}>
              <Link href={`/runs/${encodeURIComponent(r.id)}`} className="run-row">
                <span className="mono run-name">Run {r.id.slice(0, 8)}</span>
                <Badge status={r.status} />
                <span className="hint">
                  v{r.scenarioVersion} · seed <span className="mono">{r.seed}</span> · {fmt(r.numPaths)} paths · {when(r.createdAt)}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
