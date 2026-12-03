import { EventSchema } from "@lensym/proto/event";
import { expect, test } from "vitest";
import { parseKinds, parseU32 } from "./results.ts";

test.each([["0", 0], ["4294967295", 4294967295], ["007", 7]])("parseU32 accepts %s", (s, n) => {
  expect(parseU32(s)).toBe(n);
});

// The kinds filter reads the kind from the first stored byte: valid only if every Event field is a oneof case numbered <= 15.
test("Event is only the kind oneof, with one-tag-byte field numbers", () => {
  expect(EventSchema.fields.every((f) => f.oneof && f.number <= 15)).toBe(true);
});

test("parseKinds maps case names to field numbers", () => {
  expect(parseKinds("priceStep,takeSnapshot")).toEqual([1, 8]);
  for (const s of ["", "priceStep,", "nope", "price_step", undefined]) expect(parseKinds(s), String(s)).toBeUndefined();
});

test.each([["4294967296"], ["-1"], ["1.5"], [""], ["1e3"], [undefined], [["1"]]])("parseU32 rejects %j", (s) => {
  expect(parseU32(s)).toBeUndefined();
});
