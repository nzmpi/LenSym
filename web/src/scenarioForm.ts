// The parameter form's fields <-> scenario ProtoJSON (proto/lensym/v1/scenario.proto). Conversions use BigInt,
// so a value is saved exactly or rejected, never rounded. ProtoJSON omits zero values, so a missing field reads as 0.

type Spec = Record<string, any>;
type Kind = "u32" | "u64" | "wad" | "swad";
// Spec value = form value × factor.
export type Field = { key: string; label: string; unit: string; path: (string | number)[]; factor: bigint; kind: Kind; min?: bigint; max?: bigint };
export type Section = { title: string; fields: Field[] };

const WAD = 10n ** 18n;
const PCT_WAD = 10n ** 16n; // 1% as wad
const MAX: Partial<Record<Kind, bigint>> = { u32: 2n ** 32n - 1n, u64: 2n ** 64n - 1n };

const field = (key: string, label: string, unit: string, path: Field["path"], factor: bigint, kind: Kind, lim: { min?: bigint; max?: bigint } = {}): Field =>
  ({ key, label, unit, path, factor, kind, min: lim.min, max: lim.max ?? MAX[kind] });
// The engine's limits (engine lensym-sim lib.rs, lensym-market oracle.rs and liquidity.rs); the API checks only the schema.
const POSITIVE = { min: 1n };
export const MAX_SNAPSHOTS = 10_000n;

export function sections(spec: Spec): Section[] {
  const out: Section[] = [
    {
      title: "General",
      fields: [
        field("horizon", "Horizon", "h", ["horizonMs"], 3_600_000n, "u64"),
        field("snapshot", "Snapshot interval", "min", ["snapshotIntervalMs"], 60_000n, "u64", POSITIVE),
      ],
    },
  ];
  (spec.assets ?? []).forEach((a: Spec, i: number) => {
    const p = (...rest: string[]) => ["assets", i, ...rest];
    out.push({
      title: a.symbol || `Asset ${i + 1}`,
      fields: [
        field(`a${i}.price`, "Initial price", "USD", p("initialPrice"), WAD, "wad", { min: 10n ** 10n }),
        field(`a${i}.vol`, "Volatility", "% per year", p("priceProcess", "gbm", "volatility"), PCT_WAD, "wad"),
        field(`a${i}.drift`, "Drift", "% per year", p("priceProcess", "gbm", "drift"), PCT_WAD, "swad"),
        field(`a${i}.depth`, "Liquidity depth", "USD per 1% move", p("liquidity", "depthUsd"), WAD, "wad", POSITIVE),
        field(`a${i}.heartbeat`, "Oracle heartbeat", "s", p("oracle", "heartbeatMs"), 1000n, "u64", POSITIVE),
        field(`a${i}.deviation`, "Oracle deviation threshold", "%", p("oracle", "deviationThresholdBps"), 100n, "u32"),
        field(`a${i}.latency`, "Oracle latency", "s", p("oracle", "latencyMs"), 1000n, "u64"),
      ],
    });
  });
  if (spec.bridge)
    out.push({
      title: "Bridge",
      fields: [
        field("bridge.delay", "Bridge delay", "min", ["bridge", "delayMs"], 60_000n, "u64"),
        field("bridge.drop", "Drop probability", "%", ["bridge", "dropProbability"], PCT_WAD, "wad", { max: WAD }),
      ],
    });
  return out;
}

// Exact decimal of v / factor; shortcut: a non-terminating one (e.g. 1 ms in hours) is cut at 18 digits,
// which is display only, as unchanged fields are never written back.
export function format(v: bigint, factor: bigint) {
  const sign = v < 0n ? "-" : "";
  const a = v < 0n ? -v : v;
  let rem = a % factor;
  let frac = "";
  for (let i = 0; rem !== 0n && i < 18; i++) {
    rem *= 10n;
    frac += rem / factor;
    rem %= factor;
  }
  return sign + (a / factor) + (frac ? "." + frac : "");
}

const get = (spec: Spec, path: Field["path"]) => path.reduce<unknown>((o, k) => (o as Spec | undefined)?.[k], spec);

// The form's text for a field of `spec`.
export function display(spec: Spec, f: Field) {
  const raw = String(get(spec, f.path) ?? "0") || "0";
  try {
    return format(BigInt(raw), f.factor);
  } catch {
    return raw; // not an integer string: shown as is; parse() rejects it if edited
  }
}

// The spec value for a form text, or the error to show.
export function parse(text: string, f: Field): { value: string | number } | { error: string } {
  const m = (f.kind === "swad" ? /^(-?)(\d+)(?:\.(\d+))?$/ : /^()(\d+)(?:\.(\d+))?$/).exec(text.trim());
  if (!m) return { error: f.kind === "swad" ? "Enter a number, e.g. 0, -5 or 2.5." : "Enter a number, e.g. 60 or 0.5." };
  const [, sign, int, frac = ""] = m;
  const n = BigInt(sign + int + frac) * f.factor;
  const d = 10n ** BigInt(frac.length);
  if (n % d !== 0n) return { error: `Too many decimal places for ${f.unit}.` };
  const v = n / d;
  if (f.min !== undefined && v < f.min) return { error: f.min === 1n ? "Must be more than 0." : `At least ${format(f.min, f.factor)}.` };
  if (f.max !== undefined && v > f.max) return { error: `At most ${format(f.max, f.factor)}.` };
  return { value: f.kind === "u32" ? Number(v) : String(v) };
}

// Edits that differ from the spec's own value, by field key.
// So "24.0" for 24 is no change; an edit that doesn't parse is one.
export function changes(spec: Spec, fields: Field[], edits: Record<string, string>) {
  return fields.filter((f) => {
    const e = edits[f.key];
    if (e === undefined || e === display(spec, f)) return false;
    const r = parse(e, f);
    return "error" in r || String(r.value) !== (String(get(spec, f.path) ?? "0") || "0");
  });
}

// A copy of `spec` with the changed fields set, or the errors by field key. Unchanged fields keep their stored value.
export function applyEdits(spec: Spec, fields: Field[], edits: Record<string, string>): { spec: Spec } | { errors: Record<string, string> } {
  const out = structuredClone(spec);
  const errors: Record<string, string> = {};
  const changed = changes(spec, fields, edits);
  for (const f of changed) {
    const r = parse(edits[f.key], f);
    if ("error" in r) {
      errors[f.key] = r.error;
      continue;
    }
    let o = out;
    for (const k of f.path.slice(0, -1)) o = o[k] ??= {};
    o[f.path[f.path.length - 1]] = r.value;
  }
  // Snapshots at 0, interval, ... before the horizon plus one at it: the engine allows fewer than 10,000.
  const keys = changed.map((f) => f.key);
  const on = keys.includes("snapshot") ? "snapshot" : keys.includes("horizon") ? "horizon" : undefined;
  if (on && !errors.horizon && !errors.snapshot) {
    const h = BigInt(out.horizonMs ?? 0);
    const i = BigInt(out.snapshotIntervalMs ?? 0);
    if (i > 0n && (h + i - 1n) / i >= MAX_SNAPSHOTS) errors[on] = "Over 10,000 snapshots: use a shorter horizon or a longer interval.";
  }
  return Object.keys(errors).length ? { errors } : { spec: out };
}

// A scenario with `morphoMarkets` is a Morpho Blue one (and no asset has a `reserve`); anything else is Aave v3.
export const protocol = (spec: Spec) => (spec.morphoMarkets?.length ? "Morpho Blue" : "Aave v3");

// What the form leaves alone, for the "Not editable" list.
export function fixedParts(spec: Spec) {
  const assets: Spec[] = spec.assets ?? [];
  const liq: Spec[] = spec.liquidators ?? [];
  const n = (k: number, one: string) => `${k} ${one}${k === 1 ? "" : "s"}`;
  const parts = [
    spec.morphoMarkets?.length
      ? `Morpho market parameters (${spec.morphoMarkets.map((m: Spec) => m.name).join(", ")}: loan and collateral asset, LLTV, fee, interest rate model), decimals, price tick interval`
      : "Reserve parameters (LTV, liquidation threshold, bonus, reserve factor, protocol fee, rate strategy), decimals, price tick interval",
    `${n(spec.positions?.length ?? 0, "position")}, ${n(liq.length, "liquidator")}${liq.length ? ` (${liq.map((l) => l.name).join(", ")})` : ""}`,
  ];
  for (const a of assets) {
    const shocks = a.priceProcess?.shocks?.length ?? 0;
    if (shocks) parts.push(n(shocks, `scripted ${a.symbol} price shock`));
    if (a.priceProcess?.jumps) parts.push(`${a.symbol} price jumps`);
    if (a.oracle?.viaBridge) parts.push(`${a.symbol} oracle via bridge`);
  }
  for (const h of spec.bridge?.halts ?? [])
    parts.push(`Bridge halt ${format(BigInt(h.startMs ?? 0), 3_600_000n)} h to ${format(BigInt(h.endMs ?? 0), 3_600_000n)} h`);
  if (spec.withdrawals?.length) parts.push(n(spec.withdrawals.length, "scripted withdrawal"));
  return parts;
}
