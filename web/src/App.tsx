import { Suspense, lazy, useEffect, useRef, useState, type AnchorHTMLAttributes, type MouseEvent } from "react";
import { ApiError, api } from "./api.ts";
import { match, navigate, usePathname, type Route } from "./router.ts";
import { RunPage } from "./Run.tsx";
import { Scenarios } from "./Scenarios.tsx";

// Lazy: Recharts is large and only the Results view uses it.
const ResultsPage = lazy(() => import("./Results.tsx").then((m) => ({ default: m.ResultsPage })));

// An <a> that navigates in-app; modified clicks (new tab, etc.) keep the browser's behaviour.
export function Link({ href, onClick, ...rest }: AnchorHTMLAttributes<HTMLAnchorElement> & { href: string }) {
  const click = (e: MouseEvent<HTMLAnchorElement>) => {
    onClick?.(e);
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    navigate(href);
  };
  return <a href={href} onClick={click} {...rest} />;
}

type ApiState = "checking" | "online" | "degraded" | "down";
const API_LABEL: Record<ApiState, string> = {
  checking: "Checking API…",
  online: "API online",
  degraded: "API degraded",
  down: "API unreachable",
};

// Polls GET /health: 200 online, 503 (a database down) degraded, no answer unreachable.
function useApiState() {
  const [state, setState] = useState<ApiState>("checking");
  useEffect(() => {
    const check = () =>
      api.health().then(
        () => setState("online"),
        (e) => setState(e instanceof ApiError && e.status === 503 ? "degraded" : "down"),
      );
    check();
    const t = setInterval(check, 15_000);
    return () => clearInterval(t);
  }, []);
  return state;
}

function title(r: Route) {
  switch (r.page) {
    case "scenarios":
      return r.name ?? "Scenarios";
    case "run":
      return `Run ${r.id.slice(0, 8)}`;
    case "results":
      return r.tab === "events" ? `Event log, path ${r.path}` : `Results, path ${r.path}`;
    case "notFound":
      return "Page not found";
  }
}

export function App() {
  const route = match(usePathname());
  const apiState = useApiState();
  const heading = useRef<HTMLHeadingElement>(null);
  const first = useRef(true);
  const t = title(route);

  // Stepping through a run's paths stays on the page (focus stays on the path picker).
  const page = route.page === "results" ? `results/${route.id}/${route.tab}` : t;
  useEffect(() => {
    document.title = `${t} – LenSym`;
  }, [t]);
  // On in-app navigation, move focus to the new page's heading so screen readers announce it.
  // A lazy page has no heading until its chunk loads; it calls onMount, which focuses the heading then.
  const pending = useRef(false);
  useEffect(() => {
    if (first.current) first.current = false;
    else if (heading.current) heading.current.focus();
    else pending.current = true;
  }, [page]);
  const onMount = () => {
    if (pending.current) heading.current?.focus();
    pending.current = false;
  };

  return (
    <>
      <a className="skip" href="#main">
        Skip to content
      </a>
      <header className="top">
        <div className="top-in">
          <Link href="/" className="brand">
            LenSym
          </Link>
          <nav aria-label="Main">
            <Link href="/" aria-current={route.page === "scenarios" ? "page" : undefined}>
              Scenarios
            </Link>
          </nav>
          <span className="api-state" role="status">
            <span className={`dot ${apiState}`} aria-hidden="true" />
            {API_LABEL[apiState]}
          </span>
        </div>
      </header>
      <main id="main">
        {route.page === "scenarios" ? (
          // The page places its own h1 (beside the version picker).
          <Scenarios name={route.name} heading={heading} />
        ) : route.page === "run" ? (
          <RunPage key={route.id} id={route.id} heading={heading} />
        ) : route.page === "results" ? (
          <Suspense fallback={null}>
            <ResultsPage key={route.id} id={route.id} path={route.path} tab={route.tab} heading={heading} onMount={onMount} />
          </Suspense>
        ) : (
          <>
            <h1 ref={heading} tabIndex={-1}>
              {t}
            </h1>
            <p>
              Nothing here. <Link href="/">Go to scenarios</Link>
            </p>
          </>
        )}
      </main>
    </>
  );
}
