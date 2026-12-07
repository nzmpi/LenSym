import { expect, test } from "vitest";
import { HealthCheckResponse_ServingStatus as Status } from "@lensym/proto/grpc/health/v1/health";
import { buildApp } from "./app.ts";

const ok = () => Promise.resolve();
const fail = () => Promise.reject(new Error("down"));

function health(pg: () => Promise<unknown>, chSuccess: boolean, engine: () => Promise<{ status: Status }>) {
  const clients = {
    pg: { query: pg },
    clickhouse: { ping: async () => (chSuccess ? { success: true } : { success: false, error: new Error("down") }) },
    engineHealth: { check: engine },
  };
  // @ts-expect-error partial fakes of the real clients
  return buildApp(clients, { logger: false }).inject("/health");
}

const serving = async () => ({ status: Status.SERVING });

test("all up", async () => {
  const res = await health(ok, true, serving);
  expect(res.statusCode).toBe(200);
  expect(res.json()).toEqual({ postgres: "ok", clickhouse: "ok", engine: "ok" });
});

test("engine down or not serving is reported but not fatal", async () => {
  for (const engine of [fail, async () => ({ status: Status.NOT_SERVING })]) {
    const res = await health(ok, true, engine);
    expect(res.statusCode).toBe(200);
    expect(res.json()).toEqual({ postgres: "ok", clickhouse: "ok", engine: "error" });
  }
});

test("postgres or clickhouse down is 503", async () => {
  let res = await health(fail, true, serving);
  expect(res.statusCode).toBe(503);
  expect(res.json()).toEqual({ postgres: "error", clickhouse: "ok", engine: "ok" });
  res = await health(ok, false, serving);
  expect(res.statusCode).toBe(503);
  expect(res.json()).toEqual({ postgres: "ok", clickhouse: "error", engine: "ok" });
});

test("a hanging check times out as an error", async () => {
  const res = await health(() => new Promise(() => {}), true, serving);
  expect(res.statusCode).toBe(503);
  expect(res.json()).toMatchObject({ postgres: "error" });
});

test("Host allowlist: loopback names and api pass, others get 421", async () => {
  // @ts-expect-error partial fakes of the real clients
  const app = buildApp({ pg: {}, clickhouse: {}, engine: {}, engineHealth: {} }, { logger: false });
  const status = async (host: string) => (await app.inject({ url: "/nope", headers: { host } })).statusCode;
  for (const host of ["localhost:8080", "127.0.0.1", "[::1]:3000", "api:3000"]) expect(await status(host)).toBe(404);
  for (const host of ["evil.example", "localhost.evil.example", "127.0.0.1.evil.example:3000"]) expect(await status(host)).toBe(421);
});
