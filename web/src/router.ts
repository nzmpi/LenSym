import { useSyncExternalStore } from "react";

// A few fixed routes, so a router dependency is not worth it.
export type Route =
  | { page: "scenarios"; name?: string }
  | { page: "run"; id: string }
  | { page: "results"; id: string; path: number; tab: "charts" | "events" }
  | { page: "notFound" };

export function match(pathname: string): Route {
  let s: string[];
  try {
    s = pathname.split("/").filter(Boolean).map(decodeURIComponent);
  } catch {
    return { page: "notFound" }; // malformed %-escape
  }
  if (s.length === 0 || (s.length === 1 && s[0] === "scenarios")) return { page: "scenarios" };
  if (s.length === 2 && s[0] === "scenarios") return { page: "scenarios", name: s[1] };
  if (s[0] === "runs" && s.length === 2) return { page: "run", id: s[1] };
  if (s[0] === "runs" && s[2] === "paths" && /^\d{1,10}$/.test(s[3] ?? "")) {
    if (s.length === 4) return { page: "results", id: s[1], path: Number(s[3]), tab: "charts" };
    if (s.length === 5 && s[4] === "events") return { page: "results", id: s[1], path: Number(s[3]), tab: "events" };
  }
  return { page: "notFound" };
}

// While set, in-app navigation and Back/Forward ask it first; false cancels. Set by a page with unsaved edits.
let guard: (() => boolean) | undefined;
export function setNavGuard(g?: () => boolean) {
  guard = g;
}

const listeners = new Set<() => void>();
let shown = "";
const notify = () => {
  shown = location.pathname;
  listeners.forEach((l) => l());
};
// shortcut: a cancelled Back/Forward pushes the page's URL again, which drops the Forward history; fine for one form.
const onPop = () => {
  if (guard && location.pathname !== shown && !guard()) history.pushState(null, "", shown);
  else notify();
};

const subscribe = (cb: () => void) => {
  if (!listeners.size) {
    shown = location.pathname;
    addEventListener("popstate", onPop);
  }
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
    if (!listeners.size) removeEventListener("popstate", onPop);
  };
};

export function usePathname() {
  return useSyncExternalStore(subscribe, () => location.pathname);
}

export function navigate(to: string) {
  if (to === location.pathname || (guard && !guard())) return;
  history.pushState(null, "", to);
  notify();
}
