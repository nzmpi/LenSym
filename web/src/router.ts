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

const subscribe = (cb: () => void) => {
  addEventListener("popstate", cb);
  return () => removeEventListener("popstate", cb);
};

export function usePathname() {
  return useSyncExternalStore(subscribe, () => location.pathname);
}

export function navigate(to: string) {
  if (to === location.pathname) return;
  history.pushState(null, "", to);
  dispatchEvent(new PopStateEvent("popstate"));
}
