// Pure helpers for the Results view: exact U256 formatting, event text and event-log paging.
import type { EventKind, EventPage, LogEvent } from "./api.ts";

// The engine stores per-path detail only below this path (api/src/results.ts DETAIL_PATHS).
export const DETAIL_PATHS = 1000;
export const U256_MAX = (2n ** 256n - 1n).toString();

const group = (n: bigint) => n.toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");

// A decimal integer string scaled by 10^decimals, exactly: rounded half up to `dp` places, or (no dp) all
// places with trailing zeros dropped. Thousands are grouped.
export function fmtUnits(s: string, decimals: number, dp?: number) {
  let v = BigInt(s);
  const neg = v < 0n;
  if (neg) v = -v;
  let d = decimals;
  if (dp !== undefined && dp < decimals) {
    const q = 10n ** BigInt(decimals - dp);
    v = (v + q / 2n) / q;
    d = dp;
  }
  const scale = 10n ** BigInt(d);
  let frac = d ? (v % scale).toString().padStart(d, "0") : "";
  if (dp === undefined) frac = frac.replace(/0+$/, "");
  else frac = frac.padEnd(dp, "0");
  return (neg ? "-" : "") + group(v / scale) + (frac ? "." + frac : "");
}

// Wad USD -> "$1,234.56"; small prices (under $10) keep 6 places so a stablecoin's moves show.
export const usd = (wad: string) => "$" + fmtUnits(wad, 18, 2);
export const price = (wad: string) => "$" + fmtUnits(wad, 18, BigInt(wad) < 10n * 10n ** 18n ? 6 : 2);
// Health factor (wad); the engine writes U256::MAX when no account has debt.
export const hf = (wad: string) => (wad === U256_MAX ? "No debt" : fmtUnits(wad, 18, 4));
export const count = (s: string) => group(BigInt(s));

// Approximate number for chart plotting only (never for displayed values).
export const wadNum = (wad: string) => Number(wad) / 1e18;

// The engine's run metrics (lensym-runner METRICS): label and how to show the value.
export const METRICS: Record<string, [label: string, fmt: (s: string) => string]> = {
  deficit_usd: ["Bad debt (USD)", usd],
  insolvent_debt_usd: ["Insolvent debt (USD)", usd],
  liquidations: ["Liquidations", count],
  debt_repaid_usd: ["Debt repaid (USD)", usd],
  collateral_seized_usd: ["Collateral seized (USD)", usd],
  min_hf: ["Lowest health factor", hf],
  withdrawals_failed: ["Withdrawals failed", count],
  withdrawals_unserved_usd: ["Withdrawals unserved (USD)", usd],
};

// Simulated ms -> "HH:MM:SS.mmm".
export function ts(ms: string | number) {
  const t = Number(ms);
  const z = (n: number, w = 2) => String(n).padStart(w, "0");
  return `${z(Math.floor(t / 3_600_000))}:${z(Math.floor(t / 60_000) % 60)}:${z(Math.floor(t / 1000) % 60)}.${z(t % 1000, 3)}`;
}

// Milliseconds -> "45 s", "30 min", "1 min 12 s".
export function dur(ms: string | number) {
  const s = Math.round(Number(ms) / 1000);
  if (s < 60) return `${s} s`;
  return `${Math.floor(s / 60)} min` + (s % 60 ? ` ${s % 60} s` : "");
}

// The parts of a lensym.v1.Scenario (ProtoJSON, defaults omitted) the Results view names things from.
export type Spec = {
  horizonMs?: string;
  assets?: { symbol: string; decimals?: number }[];
  positions?: { account: string }[];
  liquidators?: { name: string }[];
  withdrawals?: { account: string; asset: string; amount: string }[];
};
export const assetName = (spec: Spec | undefined, i: number) => spec?.assets?.[i]?.symbol ?? `asset ${i}`;
export const liquidatorName = (spec: Spec | undefined, i: number) => spec?.liquidators?.[i]?.name ?? `liquidator ${i}`;
export const accountName = (spec: Spec | undefined, i: number) => spec?.positions?.[i]?.account ?? `account ${i}`;

// ProtoJSON bytes (base64, big-endian) -> decimal string.
export function bytesToDec(b64: string) {
  let v = 0n;
  for (const c of atob(b64)) v = (v << 8n) | BigInt(c.charCodeAt(0));
  return v.toString();
}

export const KINDS: [EventKind, string][] = [
  ["priceStep", "Price step"],
  ["heartbeat", "Heartbeat"],
  ["oracleArrival", "Oracle arrival"],
  ["withdraw", "Withdrawal"],
  ["liquidationAttempt", "Liquidation attempt"],
  ["sendCapital", "Capital sent"],
  ["capitalArrival", "Capital arrival"],
  ["takeSnapshot", "Snapshot"],
];

type Ev = { [K in EventKind]?: Record<string, string | number | undefined> };

// The event's kind and a one-line description, with names from the scenario.
export function describe(event: Record<string, unknown>, spec?: Spec): { kind: EventKind; detail: string } {
  const [kind, b = {}] = Object.entries(event as Ev)[0] as [EventKind, Record<string, string | number | undefined>];
  const n = (k: string) => Number(b[k] ?? 0);
  switch (kind) {
    case "priceStep":
      return { kind, detail: `${assetName(spec, n("asset"))} next true-price point` };
    case "heartbeat":
      return { kind, detail: `${assetName(spec, n("asset"))} heartbeat` };
    case "oracleArrival":
      return {
        kind,
        detail: `${assetName(spec, n("asset"))} oracle update #${b.seq ?? 0} → ${price(bytesToDec(String(b.price ?? "")))}, published at ${ts(b.publishedAt ?? 0)}`,
      };
    case "withdraw": {
      const w = spec?.withdrawals?.[n("index")];
      if (!w) return { kind, detail: `Withdrawal #${n("index")}` };
      const dec = spec?.assets?.find((a) => a.symbol === w.asset)?.decimals ?? 0;
      return { kind, detail: `${w.account} withdraws ${w.amount === U256_MAX ? "all" : fmtUnits(w.amount, dec)} ${w.asset}` };
    }
    case "liquidationAttempt":
      return { kind, detail: `${liquidatorName(spec, n("liquidator"))} tries to liquidate ${accountName(spec, n("borrower"))}` };
    case "sendCapital":
      return { kind, detail: `${liquidatorName(spec, n("liquidator"))} sends bridged capital` };
    case "capitalArrival":
      return { kind, detail: `${liquidatorName(spec, n("liquidator"))}’s bridged capital arrives` };
    default:
      return { kind: "takeSnapshot", detail: "Metrics snapshot" };
  }
}

// Event log state, paged by afterSeq. `next` is the afterSeq for the next page; null when the log is complete.
export type Log = { events: LogEvent[]; next: number | null };
export const EMPTY_LOG: Log = { events: [], next: -1 };
// Appends a page, ignoring one that does not continue the log (a late reply to an earlier request).
export function appendPage(log: Log, page: EventPage, afterSeq: number): Log {
  if (afterSeq !== log.next) return log;
  return { events: [...log.events, ...page.events], next: page.nextAfterSeq };
}
