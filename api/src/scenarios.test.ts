import { readFileSync } from "node:fs";
import { expect, test } from "vitest";
import { buildApp } from "./app.ts";
import { canonicalScenario, InvalidScenario } from "./scenarios.ts";

const bundled = JSON.parse(readFileSync(new URL("../../scenarios/price-crash.json", import.meta.url), "utf8"));

test("a bundled scenario is already canonical", () => {
  expect(canonicalScenario(bundled, "price-crash")).toEqual(bundled);
});

test("numbers for uint64 fields are canonicalised to strings", () => {
  expect(canonicalScenario({ name: "x", horizonMs: 5 }).horizonMs).toBe("5");
});

test.each([
  ["unknown field", { ...bundled, bogus: 1 }, "price-crash"],
  ["wrong type", { ...bundled, horizonMs: "abc" }, "price-crash"],
  ["not an object", [1], "price-crash"],
  ["bad name", { name: "Bad_Name" }, undefined],
  ["no name", {}, undefined],
  ["name differs from path", bundled, "other"],
])("rejects: %s", (_, json, name) => {
  expect(() => canonicalScenario(json, name)).toThrow(InvalidScenario);
});

test("POST an invalid scenario is 400 before touching the database", async () => {
  // @ts-expect-error pg is never reached
  const app = buildApp({ pg: {} }, { logger: false });
  const res = await app.inject({ method: "POST", url: "/scenarios/price-crash/versions", payload: { ...bundled, bogus: 1 } });
  expect(res.statusCode).toBe(400);
});
