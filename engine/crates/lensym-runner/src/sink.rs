//! Where a run's rows go. The runner writes only through [`ResultSink`].
//!
//! [`FileSink`] writes a run directory of JSON Lines files, one per table:
//! `events`, `path_timeseries`, `liquidations`, `path_summary`. Every row carries
//! `run_id` and `path`; U256 values are base-10 strings. An `events` row holds its
//! position in the log (`seq`) and the hex prost encoding of the event, so a path's log
//! (and its hash) can be rebuilt.
//!
//! Every path gets its `path_summary` row; only paths below [`DETAIL_PATHS`] also get
//! `events`, `path_timeseries` and `liquidations` rows. Runs are deterministic, so any
//! other path is rebuilt from the scenario, seed and path index.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use lensym_engine::{EventLog, hex};
use lensym_sim::Event;
use lensym_sim::metrics::PathMetrics;
use prost::Message;
use serde_json::{Value, json};

/// One finished path.
pub struct PathBatch {
    pub path: u32,
    pub log: EventLog<Event>,
    pub metrics: PathMetrics,
}

/// Paths `0..DETAIL_PATHS` get detail rows (events, timeseries, liquidations); at 1M
/// paths, detail for all of them would be about 15 billion rows.
pub const DETAIL_PATHS: u32 = 1_000;

impl PathBatch {
    /// Whether this path's detail rows are written.
    pub fn detail(&self) -> bool {
        self.path < DETAIL_PATHS
    }
}

pub trait ResultSink {
    /// Writes one path's rows; returns how many.
    fn write_batch(&mut self, batch: &PathBatch) -> io::Result<u64>;
    /// Makes every written row durable. Called once, also after a cancel.
    fn finish(&mut self) -> io::Result<()>;
    /// Deletes every row of this run, after it was cancelled or failed. Default: keeps them.
    fn discard(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const TABLES: [&str; 4] = ["events", "path_timeseries", "liquidations", "path_summary"];

pub struct FileSink {
    run_id: String,
    dir: PathBuf,
    files: [BufWriter<File>; 4],
}

impl FileSink {
    /// Creates `<root>/<run_id>/`; fails if it exists. `run_id` is untrusted (it names a
    /// directory), so only `[A-Za-z0-9_-]` is accepted.
    pub fn create(root: &Path, run_id: &str) -> io::Result<Self> {
        let ok = !run_id.is_empty()
            && run_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if !ok {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "run_id must be non-empty [A-Za-z0-9_-]",
            ));
        }
        fs::create_dir_all(root)?;
        let dir = root.join(run_id);
        fs::create_dir(&dir)?;
        let open = |t: &str| File::create_new(dir.join(format!("{t}.jsonl"))).map(BufWriter::new);
        let files = [
            open(TABLES[0])?,
            open(TABLES[1])?,
            open(TABLES[2])?,
            open(TABLES[3])?,
        ];
        Ok(Self {
            run_id: run_id.into(),
            dir,
            files,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn row(&mut self, table: usize, path: u32, mut row: Value) -> io::Result<()> {
        row["run_id"] = json!(self.run_id);
        row["path"] = json!(path);
        serde_json::to_writer(&mut self.files[table], &row)?;
        self.files[table].write_all(b"\n")
    }
}

impl ResultSink for FileSink {
    fn write_batch(&mut self, b: &PathBatch) -> io::Result<u64> {
        let m = &b.metrics;
        let s = &m.summary;
        let strs = |v: &[ruint::aliases::U256]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let row = json!({
            "deficit": strs(&s.deficit),
            "deficit_usd": s.deficit_usd.to_string(),
            "insolvent_debt_usd": s.insolvent_debt_usd.to_string(),
            "liquidations": s.liquidations,
            "debt_repaid_usd": s.debt_repaid_usd.to_string(),
            "collateral_seized_usd": s.collateral_seized_usd.to_string(),
            "liquidators": s.liquidators.iter().map(|l| json!({
                "liquidations": l.liquidations,
                "pnl_usd": l.pnl_usd.to_string(),
                "wallet": strs(&l.wallet),
            })).collect::<Vec<_>>(),
            "min_hf": s.min_hf.to_string(),
            "max_abs_oracle_error_bps": s.max_abs_oracle_error_bps,
            "max_staleness_ms": s.max_staleness_ms,
            "withdrawals_served": s.withdrawals_served,
            "withdrawals_failed": s.withdrawals_failed,
            "withdrawals_unserved_usd": s.withdrawals_unserved_usd.to_string(),
            "log_hash": hex(&b.log.hash()),
        });
        self.row(3, b.path, row)?;
        if !b.detail() {
            return Ok(1);
        }
        for (seq, e) in b.log.entries().iter().enumerate() {
            let row =
                json!({"seq": seq, "time_ms": e.time_ms, "event": hex(&e.event.encode_to_vec())});
            self.row(0, b.path, row)?;
        }
        for s in &m.snapshots {
            let row = json!({
                "time_ms": s.time_ms,
                "reserves": s.reserves.iter().map(|r| json!({
                    "supplied": r.supplied.to_string(),
                    "debt": r.debt.to_string(),
                    "cash": r.cash.to_string(),
                    "utilisation": r.utilisation.to_string(),
                    "liquidity_rate": r.liquidity_rate.to_string(),
                    "variable_borrow_rate": r.variable_borrow_rate.to_string(),
                    "deficit": r.deficit.to_string(),
                    "treasury_accrued": r.treasury_accrued.to_string(),
                    "treasury_fees": r.treasury_fees.to_string(),
                })).collect::<Vec<_>>(),
                "prices": s.prices.iter().map(|p| json!({
                    "true_price": p.true_price.to_string(),
                    "on_chain_price": p.on_chain_price.to_string(),
                    "error_bps": p.error_bps,
                    "staleness_ms": p.staleness_ms,
                })).collect::<Vec<_>>(),
                "hf_buckets": s.hf_buckets.iter().map(|h| json!({
                    "accounts": h.accounts,
                    "debt_usd": h.debt_usd.to_string(),
                })).collect::<Vec<_>>(),
                "liquidatable_debt_usd": s.liquidatable_debt_usd.to_string(),
                "min_hf": s.min_hf.to_string(),
            });
            self.row(1, b.path, row)?;
        }
        for l in &m.liquidations {
            let row = json!({
                "time_ms": l.time_ms,
                "liquidator": l.liquidator,
                "borrower": l.borrower,
                "collateral": l.collateral,
                "debt": l.debt,
                "debt_repaid": l.debt_repaid.to_string(),
                "collateral_seized": l.collateral_seized.to_string(),
                "protocol_fee": l.protocol_fee.to_string(),
                "bad_debt": l.bad_debt,
                "debt_repaid_usd": l.debt_repaid_usd.to_string(),
                "collateral_seized_usd": l.collateral_seized_usd.to_string(),
            });
            self.row(2, b.path, row)?;
        }
        let rows = b.log.entries().len() + m.snapshots.len() + m.liquidations.len() + 1;
        Ok(rows as u64)
    }

    fn finish(&mut self) -> io::Result<()> {
        for f in &mut self.files {
            f.flush()?;
            f.get_ref().sync_all()?;
        }
        File::open(&self.dir)?.sync_all()
    }
}
