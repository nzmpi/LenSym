import { expect, test } from "vitest";
import { QUEUED_NOTE, clock, eta, isActive, latest, parsePaths, randomSeed, seedOk } from "./run.ts";

test("seed is a uint64 decimal string", () => {
  expect(seedOk("0")).toBe(true);
  expect(seedOk("18446744073709551615")).toBe(true);
  expect(seedOk("18446744073709551616")).toBe(false);
  for (const s of ["", "-1", "1.5", " 1", "1e3", "abc"]) expect(seedOk(s)).toBe(false);
  for (let i = 0; i < 20; i++) expect(seedOk(randomSeed())).toBe(true);
});

test("paths are 1 to 1,000,000", () => {
  expect(parsePaths("1")).toBe(1);
  expect(parsePaths("1000000")).toBe(1_000_000);
  for (const s of ["0", "1000001", "", "1.5", "-3", "1,000", "abc"]) expect(parsePaths(s)).toBeUndefined();
});

test("clock and eta", () => {
  expect(clock(7_900)).toBe("0:07");
  expect(clock(754_000)).toBe("12:34");
  expect(clock(3_723_000)).toBe("1:02:03");
  expect(eta(0, 100, 5000)).toBeUndefined();
  expect(eta(100, 100, 5000)).toBeUndefined();
  expect(eta(50, 100, 10_000)).toBe("About 10 s left");
  expect(eta(10, 100, 60_000)).toBe("About 9 min left");
});

test("a queued run is active and says why it waits", () => {
  for (const s of ["pending", "queued", "running"]) expect(isActive(s)).toBe(true);
  for (const s of ["completed", "failed", "cancelled"]) expect(isActive(s)).toBe(false);
  expect(QUEUED_NOTE).toBe("Queued behind another run");
});

test("a late unfinished reply does not replace a finished run", () => {
  const run = (status: string, id = "a") => ({ id, status });
  const cancelled = run("cancelled");
  expect(latest(cancelled, run("queued"))).toBe(cancelled);
  for (const [cur, next] of [
    [undefined, run("queued")],
    [run("queued"), run("running")],
    [run("queued"), run("cancelled")],
    [cancelled, run("queued", "b")], // another run's page
  ] as const)
    expect(latest(cur, next)).toBe(next);
});
