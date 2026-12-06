import { readFileSync } from "node:fs";
import { expect, test } from "vitest";
import { applyEdits, changes, display, fixedParts, format, parse, protocol, sections } from "./scenarioForm.ts";

const spec = JSON.parse(readFileSync(new URL("../../scenarios/bridge-outage.json", import.meta.url), "utf8"));
const fields = sections(spec).flatMap((s) => s.fields);
const f = (key: string) => fields.find((x) => x.key === key)!;

test("sections show the bundled scenario in form units", () => {
  expect(sections(spec).map((s) => s.title)).toEqual(["General", "WETH", "USDX", "Bridge"]);
  const shown = Object.fromEntries(fields.map((x) => [x.key, display(spec, x)]));
  expect(shown).toMatchObject({
    horizon: "24", snapshot: "5", "a0.price": "3000", "a0.vol": "60", "a0.drift": "0", "a0.depth": "5000000",
    "a0.heartbeat": "3600", "a0.deviation": "0.5", "a0.latency": "12", "a1.vol": "1", "bridge.delay": "20", "bridge.drop": "0",
  });
  expect(sections({ ...spec, bridge: undefined }).map((s) => s.title)).not.toContain("Bridge");
  // ProtoJSON drops zero values: a missing field reads as 0.
  expect(display({}, f("a0.drift"))).toBe("0");
});

test("parse is exact or an error", () => {
  expect(parse("2.5", f("a0.drift"))).toEqual({ value: "25000000000000000" });
  expect(parse("-5", f("a0.drift"))).toEqual({ value: "-50000000000000000" });
  expect(parse("-5", f("a0.vol"))).toHaveProperty("error");
  expect(parse("0.25", f("a0.deviation"))).toEqual({ value: 25 }); // bps are JSON numbers
  expect(parse("0.255", f("a0.deviation"))).toEqual({ error: "Too many decimal places for %." });
  expect(parse("0.5", f("horizon"))).toEqual({ value: "1800000" });
  expect(parse("101", f("bridge.drop"))).toEqual({ error: "At most 100." });
  expect(parse("1e3", f("horizon"))).toHaveProperty("error");
  expect(parse("", f("horizon"))).toHaveProperty("error");
  expect(format(1000n, 3_600_000n)).toBe("0.000277777777777777"); // non-terminating: cut
});

test("applyEdits writes only changed fields and keeps the rest", () => {
  const r = applyEdits(spec, fields, { horizon: "12", "a0.price": "3000", "a1.deviation": "0.2", "bridge.drop": "1.5" });
  if (!("spec" in r)) throw new Error("expected a spec");
  expect(r.spec.horizonMs).toBe("43200000");
  expect(r.spec.assets[1].oracle.deviationThresholdBps).toBe(20);
  expect(r.spec.bridge.dropProbability).toBe("15000000000000000");
  expect(r.spec.assets[0]).toEqual(spec.assets[0]);
  expect(spec.horizonMs).toBe("86400000"); // input untouched
  // A missing nested message is created.
  const bare = applyEdits({ name: "x", assets: [{ symbol: "A" }] }, sections({ assets: [{}] }).flatMap((s) => s.fields), { "a0.vol": "10" });
  expect(bare).toEqual({ spec: { name: "x", assets: [{ symbol: "A", priceProcess: { gbm: { volatility: "100000000000000000" } } }] } });
  expect(applyEdits(spec, fields, { horizon: "x", snapshot: "5" })).toEqual({ errors: { horizon: "Enter a number, e.g. 60 or 0.5." } });
});

test("fixedParts lists what the form leaves alone", () => {
  expect(fixedParts(spec).slice(1)).toEqual([
    "6 positions, 2 liquidators (fast-bot, slow-bot)",
    "12 scripted WETH price shocks",
    "WETH oracle via bridge",
    "Bridge halt 5 h to 11 h",
  ]);
});

test("the engine's limits are checked before saving", () => {
  expect(parse("0", f("snapshot"))).toEqual({ error: "Must be more than 0." });
  expect(parse("0", f("a0.heartbeat"))).toEqual({ error: "Must be more than 0." });
  expect(parse("0", f("a0.depth"))).toEqual({ error: "Must be more than 0." });
  expect(parse("0.000000009", f("a0.price"))).toEqual({ error: "At least 0.00000001." });
  expect(parse("0.00000001", f("a0.price"))).toEqual({ value: "10000000000" });
  expect(parse("0", f("a0.latency"))).toEqual({ value: "0" });
  // ceil(horizon / interval) must stay under 10,000; the error goes on the field that changed.
  expect(applyEdits(spec, fields, { snapshot: "0.1" })).toEqual({
    errors: { snapshot: "Over 10,000 snapshots: use a shorter horizon or a longer interval." },
  });
  expect(applyEdits(spec, fields, { horizon: "834" })).toHaveProperty("errors.horizon"); // 10,008 at 5 min
  expect(applyEdits(spec, fields, { horizon: "833.25" })).toHaveProperty("spec"); // 9,999
});

test("an edit equal to the stored value is no change", () => {
  expect(changes(spec, fields, { horizon: "24.0", "a0.deviation": "0.50", "bridge.drop": "0" })).toEqual([]);
  expect(changes(spec, fields, { horizon: "x" }).map((x) => x.key)).toEqual(["horizon"]);
});

test("protocol is read from the scenario, and Morpho's fixed parts name its markets", () => {
  const morpho = JSON.parse(readFileSync(new URL("../../scenarios/morpho-price-crash.json", import.meta.url), "utf8"));
  expect(protocol(spec)).toBe("Aave v3");
  expect(protocol(morpho)).toBe("Morpho Blue");
  expect(fixedParts(morpho)[0]).toMatch(/^Morpho market parameters \(weth-usdx-86: .*LLTV/);
  expect(fixedParts(spec)[0]).toMatch(/^Reserve parameters/);
});
