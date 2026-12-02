import { expect, test } from "vitest";
import { BadRequest, MAX_PATHS, parseStart } from "./runs.ts";

const ok = { scenarioId: "price-crash", seed: "18446744073709551615", numPaths: MAX_PATHS };

test("accepts a valid body; the seed stays an exact decimal string", () => {
  expect(parseStart(ok)).toEqual({ ...ok, scenarioVersion: undefined });
  expect(parseStart({ ...ok, seed: "007", scenarioVersion: 2 })).toMatchObject({ seed: "7", scenarioVersion: 2 });
});

test.each([
  [null],
  [[]],
  [{ ...ok, scenarioId: 1 }],
  [{ ...ok, scenarioVersion: 0 }],
  [{ ...ok, scenarioVersion: 1.5 }],
  [{ ...ok, scenarioVersion: 2 ** 31 }],
  [{ ...ok, seed: 1 }],
  [{ ...ok, seed: "18446744073709551616" }],
  [{ ...ok, seed: "-1" }],
  [{ ...ok, seed: "1e3" }],
  [{ ...ok, seed: "" }],
  [{ ...ok, numPaths: 0 }],
  [{ ...ok, numPaths: MAX_PATHS + 1 }],
  [{ ...ok, numPaths: "10" }],
])("rejects %j", (body) => {
  expect(() => parseStart(body)).toThrow(BadRequest);
});
