import { expect, test } from "vitest";
import { parseKinds, parseU32 } from "./results.ts";

test.each([["0", 0], ["4294967295", 4294967295], ["007", 7]])("parseU32 accepts %s", (s, n) => {
  expect(parseU32(s)).toBe(n);
});

test("parseKinds maps case names to field numbers", () => {
  expect(parseKinds("priceStep,takeSnapshot")).toEqual([1, 8]);
  for (const s of ["", "priceStep,", "nope", "price_step", undefined]) expect(parseKinds(s), String(s)).toBeUndefined();
});

test.each([["4294967296"], ["-1"], ["1.5"], [""], ["1e3"], [undefined], [["1"]]])("parseU32 rejects %j", (s) => {
  expect(parseU32(s)).toBeUndefined();
});
