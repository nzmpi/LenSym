// Same fixture as the Rust round-trip test: both sides must read and write identical ProtoJSON.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fromJson, toJson } from "@bufbuild/protobuf";
import { ScenarioSchema } from "@lensym/proto/scenario";

const fixture = JSON.parse(
  readFileSync(new URL("../engine/crates/lensym-proto/tests/fixtures/scenario.json", import.meta.url), "utf8"),
);

test("Scenario round-trips through ProtoJSON", () => {
  const scenario = fromJson(ScenarioSchema, fixture);
  assert.equal(scenario.horizonMs, 86_400_000n);
  assert.deepEqual(toJson(ScenarioSchema, scenario), fixture);
});

test("Morpho Scenario round-trips through ProtoJSON", () => {
  const morpho = JSON.parse(
    readFileSync(new URL("../engine/crates/lensym-proto/tests/fixtures/morpho_scenario.json", import.meta.url), "utf8"),
  );
  assert.deepEqual(toJson(ScenarioSchema, fromJson(ScenarioSchema, morpho)), morpho);
});
