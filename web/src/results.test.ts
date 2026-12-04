import { expect, test } from "vitest";
import { EMPTY_LOG, U256_MAX, appendPage, bytesToDec, describe, dur, fmtUnits, hf, price, ts, usd } from "./results.ts";

test("U256 values format exactly", () => {
  // Past 2^53: a float would lose the last digits.
  expect(fmtUnits("226750233125294628431173", 18, 2)).toBe("226,750.23");
  expect(fmtUnits("123456789012345678901234567890", 18)).toBe("123,456,789,012.34567890123456789");
  expect(fmtUnits("999995", 6, 2)).toBe("1.00"); // rounds half up, carrying into the integer
  expect(fmtUnits("994999", 6, 2)).toBe("0.99");
  expect(fmtUnits("100000000000000000000", 18)).toBe("100");
  expect(fmtUnits("-1500", 3, 0)).toBe("-2");
  expect(fmtUnits(U256_MAX, 0)).toBe("115,792,089,237,316,195,423,570,985,008,687,907,853,269,984,665,640,564,039,457,584,007,913,129,639,935");
  expect(usd("0")).toBe("$0.00");
  expect(usd("9999784852562579200000")).toBe("$9,999.78");
  expect(price("3000000000000000000000")).toBe("$3,000.00");
  expect(price("999950000000000000")).toBe("$0.999950");
  expect(hf("1053061224489795918")).toBe("1.0531");
  expect(hf(U256_MAX)).toBe("No debt");
});

test("times and durations", () => {
  expect(ts("30012000")).toBe("08:20:12.000");
  expect(ts(86_400_001)).toBe("24:00:00.001");
  expect(dur("12000")).toBe("12 s");
  expect(dur(1_800_000)).toBe("30 min");
  expect(dur(72_000)).toBe("1 min 12 s");
});

test("oracle price bytes and event text", () => {
  // A real event from the API: WETH oracle update at $2,976.67…
  const b64 = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAChyndwUhSwAAA=";
  expect(bytesToDec(b64)).toBe(BigInt("0x" + "a1ca77705214b00000").toString());
  const spec = {
    assets: [{ symbol: "WETH", decimals: 18 }, { symbol: "USDX", decimals: 6 }],
    positions: [{ account: "lender" }, { account: "borrower-hf-1.05" }],
    liquidators: [{ name: "fast-bot" }],
    withdrawals: [{ account: "lender", asset: "USDX", amount: "2500000" }],
  };
  expect(describe({ oracleArrival: { asset: 0, seq: "1", publishedAt: "1008000", price: b64 } }, spec).detail).toBe(
    `WETH oracle update #1 → ${price(bytesToDec(b64))}, published at 00:16:48.000`,
  );
  expect(describe({ liquidationAttempt: { liquidator: 0, borrower: 1 } }, spec)).toEqual({
    kind: "liquidationAttempt",
    detail: "fast-bot tries to liquidate borrower-hf-1.05",
  });
  expect(describe({ withdraw: { index: 0 } }, spec).detail).toBe("lender withdraws 2.5 USDX");
  expect(describe({ heartbeat: { asset: 3 } }).detail).toBe("asset 3 heartbeat"); // no spec: indices
  expect(describe({ takeSnapshot: {} }).kind).toBe("takeSnapshot");
});

test("event pages append in order; a late reply is dropped", () => {
  const ev = (seq: number) => ({ seq, time_ms: "0", event: { takeSnapshot: {} } });
  let log = appendPage(EMPTY_LOG, { events: [ev(1), ev(5)], nextAfterSeq: 5 }, -1);
  expect(log.next).toBe(5);
  // A second reply to the first request (afterSeq -1) does not duplicate rows.
  expect(appendPage(log, { events: [ev(1), ev(5)], nextAfterSeq: 5 }, -1)).toBe(log);
  log = appendPage(log, { events: [ev(9)], nextAfterSeq: null }, 5);
  expect(log.events.map((e) => e.seq)).toEqual([1, 5, 9]);
  expect(log.next).toBeNull();
});
