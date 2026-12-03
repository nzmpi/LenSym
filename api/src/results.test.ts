import { expect, test } from "vitest";
import { parseU32 } from "./results.ts";

test.each([["0", 0], ["4294967295", 4294967295], ["007", 7]])("parseU32 accepts %s", (s, n) => {
  expect(parseU32(s)).toBe(n);
});

test.each([["4294967296"], ["-1"], ["1.5"], [""], ["1e3"], [undefined], [["1"]]])("parseU32 rejects %j", (s) => {
  expect(parseU32(s)).toBeUndefined();
});
