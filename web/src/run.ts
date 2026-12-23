// Pure helpers for the run launcher and run page.

const U64_MAX = 2n ** 64n - 1n;
export const MAX_PATHS = 1_000_000; // the engine's limit (api/src/runs.ts MAX_PATHS)

// Seeds are uint64, kept as decimal strings end to end.
export const seedOk = (s: string) => /^\d{1,20}$/.test(s) && BigInt(s) <= U64_MAX;
// The path count as a number, or undefined if it is not a whole number from 1 to MAX_PATHS.
export const parsePaths = (s: string) => (/^\d{1,7}$/.test(s) && +s >= 1 && +s <= MAX_PATHS ? +s : undefined);

export function randomSeed() {
  const a = new BigUint64Array(1);
  crypto.getRandomValues(a);
  return a[0].toString();
}

// Not finished: Results waits for these, the run page follows them live.
export const isActive = (s: string) => s === "pending" || s === "queued" || s === "running";
// The run to show when `next` arrives. Replies and live events can cross, and a finished run never restarts,
// so an older unfinished copy must not replace it.
export const latest = <R extends { id: string; status: string }>(cur: R | undefined, next: R) =>
  cur?.id === next.id && !isActive(cur.status) && isActive(next.status) ? cur : next;
export const QUEUED_NOTE = "Queued behind another run";

export const fmt = (n: number) => n.toLocaleString("en-US");

// "0:07", "12:34", "1:02:03".
export function clock(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(s / 3600);
  const mm = String(Math.floor(s / 60) % 60);
  const ss = String(s % 60).padStart(2, "0");
  return h ? `${h}:${mm.padStart(2, "0")}:${ss}` : `${mm}:${ss}`;
}

// Time left at the rate so far; undefined until there is a rate to go on.
export function eta(done: number, total: number, elapsedMs: number) {
  if (done <= 0 || elapsedMs < 3000 || done >= total) return undefined; // too early for a steady rate
  const s = Math.ceil(((total - done) * elapsedMs) / done / 1000);
  return s < 60 ? `About ${s} s left` : s < 3600 ? `About ${Math.round(s / 60)} min left` : `About ${(s / 3600).toFixed(1)} h left`;
}
