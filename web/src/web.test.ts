import { afterEach, expect, test, vi } from "vitest";
import { ApiError, api } from "./api.ts";
import { match, navigate, setNavGuard } from "./router.ts";

afterEach(() => vi.unstubAllGlobals());

test("routes", () => {
  expect(match("/")).toEqual({ page: "scenarios" });
  expect(match("/scenarios/price-crash")).toEqual({ page: "scenarios", name: "price-crash" });
  expect(match("/runs/abc")).toEqual({ page: "run", id: "abc" });
  expect(match("/runs/abc/paths/7")).toEqual({ page: "results", id: "abc", path: 7, tab: "charts" });
  expect(match("/runs/abc/paths/7/events")).toEqual({ page: "results", id: "abc", path: 7, tab: "events" });
  expect(match("/runs/abc/paths/x")).toEqual({ page: "notFound" });
  expect(match("/scenarios/%E0")).toEqual({ page: "notFound" });
});

test("api errors carry the status and the API's message", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ error: "run is running" }), { status: 409 })));
  await expect(api.metrics("r1")).rejects.toEqual(new ApiError(409, "run is running"));

  vi.stubGlobal("fetch", vi.fn(async () => { throw new TypeError("failed to fetch"); }));
  const err = await api.health().catch((e) => e);
  expect(err).toBeInstanceOf(ApiError);
  expect(err.status).toBe(0);
});

test("requests go under /api with encoded params and a JSON body", async () => {
  const fetch = vi.fn(async (_url: string, _init?: RequestInit) => new Response("{}", { status: 201 }));
  vi.stubGlobal("fetch", fetch);
  await api.events("a/b", 3, { afterSeq: 99, limit: 100, kinds: ["oracleArrival", "liquidationAttempt"] });
  expect(fetch.mock.calls[0][0]).toBe("/api/runs/a%2Fb/paths/3/events?afterSeq=99&limit=100&kinds=oracleArrival%2CliquidationAttempt");
  await api.runs({ limit: 20, status: "completed" });
  expect(fetch.mock.calls[1][0]).toBe("/api/runs?limit=20&status=completed");
  await api.startRun({ scenarioId: "price-crash", seed: "18446744073709551615", numPaths: 10 });
  const [url, init] = fetch.mock.calls[2];
  expect(url).toBe("/api/runs");
  expect(init!.method).toBe("POST");
  expect(JSON.parse(init!.body as string).seed).toBe("18446744073709551615");
});

test("a nav guard can cancel in-app navigation", () => {
  const loc = { pathname: "/scenarios/a" };
  const pushState = vi.fn((_s: unknown, _t: string, to: string) => void (loc.pathname = to));
  vi.stubGlobal("location", loc);
  vi.stubGlobal("history", { pushState });
  setNavGuard(() => false);
  navigate("/scenarios/b");
  expect(pushState).not.toHaveBeenCalled();
  setNavGuard(() => true);
  navigate("/scenarios/b");
  expect(loc.pathname).toBe("/scenarios/b");
  setNavGuard(undefined);
});
