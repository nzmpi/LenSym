import { expect, test } from "vitest";
import { loadConfig } from "./config.ts";

const env = {
  DATABASE_URL: "postgres://u:p@db/x",
  LENSYM_CLICKHOUSE_URL: "http://ch:8123",
  LENSYM_CLICKHOUSE_USER: "u",
  LENSYM_CLICKHOUSE_PASSWORD: "p",
};

test("defaults", () => {
  expect(loadConfig(env)).toMatchObject({ engineUrl: "http://127.0.0.1:50051", host: "127.0.0.1", port: 3000 });
});

test("missing required var", () => {
  for (const name of Object.keys(env)) {
    expect(() => loadConfig({ ...env, [name]: "" })).toThrow(`${name} is required`);
  }
});

test("bad port", () => {
  for (const port of ["0", "65536", "abc", "1.5"]) {
    expect(() => loadConfig({ ...env, LENSYM_API_PORT: port })).toThrow("LENSYM_API_PORT");
  }
  expect(loadConfig({ ...env, LENSYM_API_PORT: "8080" }).port).toBe(8080);
  expect(loadConfig({ ...env, LENSYM_API_PORT: "" }).port).toBe(3000);
});
