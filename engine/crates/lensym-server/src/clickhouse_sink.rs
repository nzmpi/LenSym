//! [`ClickHouseSink`]: writes a run's rows to the `lensym` ClickHouse database, in the
//! tables of `infra/clickhouse/initdb/` (which owns the layout; this never creates
//! tables). Rows are the same as [`lensym_runner::FileSink`]'s (detail rows only for
//! paths below [`lensym_runner::DETAIL_PATHS`]), with U256 as UInt256,
//! `events.event` as the raw prost bytes and `log_hash` as 32 raw bytes.
//!
//! Rows are buffered and sent as one INSERT per table every `batch_rows` rows and
//! on [`ResultSink::finish`]. Inserts are synchronous (an acknowledged INSERT is
//! committed), so a run whose `finish` returned has all its rows in ClickHouse.

use std::io;
use std::time::Duration;

use bytes::Bytes;
use clickhouse::types::UInt256;
use clickhouse::{Client, Row, RowOwned, RowWrite};
use lensym_engine::EventLog;
use lensym_runner::{PathBatch, ResultSink};
use lensym_sim::Event;
use prost::Message;
use ruint::aliases::U256;
use serde::Serialize;
use tokio::runtime::Runtime;

pub const DATABASE: &str = "lensym";
/// Default [`ClickHouseSink::batch_rows`]: few, large INSERTs (a 1M-path price-crash run
/// makes about 65), so MergeTree parts stay few; the buffer stays in the low hundreds of MB.
pub const BATCH_ROWS: usize = 250_000;
/// Bounds on each ClickHouse call, so a silent server fails the run instead of
/// hanging it (cancel is only checked between paths).
pub const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
pub const SEND_TIMEOUT: Duration = Duration::from_secs(300);
pub const END_TIMEOUT: Duration = Duration::from_secs(300);

/// Connection settings, from `LENSYM_CLICKHOUSE_URL`, `LENSYM_CLICKHOUSE_USER` and
/// `LENSYM_CLICKHOUSE_PASSWORD`.
#[derive(Clone)]
pub struct ClickHouseConfig {
    pub url: String,
    pub user: String,
    pub password: String,
}

impl ClickHouseConfig {
    pub fn from_env() -> io::Result<Self> {
        let var = |name: &str| {
            std::env::var(name).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, format!("{name} is required"))
            })
        };
        Ok(Self {
            url: var("LENSYM_CLICKHOUSE_URL")?,
            user: var("LENSYM_CLICKHOUSE_USER")?,
            password: var("LENSYM_CLICKHOUSE_PASSWORD")?,
        })
    }

    pub fn client(&self) -> Client {
        Client::default()
            .with_url(&self.url)
            .with_user(&self.user)
            .with_password(&self.password)
            .with_database(DATABASE)
            // Plain RowBinary: the crate's schema check (clickhouse-types 0.1.4) cannot
            // parse named Tuple types. Row layout is covered by tests/clickhouse.rs.
            .with_validation(false)
            // An INSERT returns only once its rows are committed, whatever the server default.
            .with_setting("async_insert", "0")
    }
}

type Reserve = (
    UInt256,
    UInt256,
    UInt256,
    UInt256,
    UInt256,
    UInt256,
    UInt256,
    UInt256,
    UInt256,
);

#[derive(Row, Serialize)]
struct EventRow {
    run_id: String,
    path: u32,
    seq: u32,
    time_ms: u64,
    /// Bytes, not Vec<u8>: a Vec serializes as an Array, not a String.
    event: Bytes,
}

#[derive(Row, Serialize)]
struct TimeseriesRow {
    run_id: String,
    path: u32,
    time_ms: u64,
    reserves: Vec<Reserve>,
    prices: Vec<(UInt256, UInt256, i64, u64)>,
    hf_buckets: Vec<(u32, UInt256)>,
    liquidatable_debt_usd: UInt256,
    min_hf: UInt256,
}

#[derive(Row, Serialize)]
struct LiquidationRow {
    run_id: String,
    path: u32,
    time_ms: u64,
    liquidator: u32,
    borrower: u32,
    collateral: u32,
    debt: u32,
    debt_repaid: UInt256,
    collateral_seized: UInt256,
    protocol_fee: UInt256,
    bad_debt: bool,
    debt_repaid_usd: UInt256,
    collateral_seized_usd: UInt256,
}

#[derive(Row, Serialize)]
struct SummaryRow {
    run_id: String,
    path: u32,
    deficit: Vec<UInt256>,
    deficit_usd: UInt256,
    insolvent_debt_usd: UInt256,
    liquidations: u64,
    debt_repaid_usd: UInt256,
    collateral_seized_usd: UInt256,
    liquidators: Vec<(u64, UInt256, Vec<UInt256>)>,
    min_hf: UInt256,
    max_abs_oracle_error_bps: Vec<u64>,
    max_staleness_ms: Vec<u64>,
    withdrawals_served: u32,
    withdrawals_failed: u32,
    withdrawals_unserved_usd: UInt256,
    log_hash: [u8; 32],
}

fn u(x: &U256) -> UInt256 {
    UInt256::from_le_bytes(x.to_le_bytes())
}

fn us(v: &[U256]) -> Vec<UInt256> {
    v.iter().map(u).collect()
}

/// Keeps a client timeout recognizable as `TimedOut`.
fn io_err(e: clickhouse::error::Error) -> io::Error {
    match e {
        clickhouse::error::Error::TimedOut => io::Error::new(io::ErrorKind::TimedOut, e),
        e => io::Error::other(e),
    }
}

fn u32_of(v: usize) -> io::Result<u32> {
    u32::try_from(v).map_err(io::Error::other)
}

pub struct ClickHouseSink {
    /// Buffered rows (all tables) that trigger a flush.
    pub batch_rows: usize,
    run_id: String,
    rt: Runtime,
    client: Client,
    events: Vec<EventRow>,
    timeseries: Vec<TimeseriesRow>,
    liquidations: Vec<LiquidationRow>,
    summaries: Vec<SummaryRow>,
}

impl ClickHouseSink {
    /// Connects and fails if any table already has rows of `run_id` (delete them with
    /// `DELETE FROM lensym.<table> WHERE run_id = ...`).
    pub fn create(config: &ClickHouseConfig, run_id: &str) -> io::Result<Self> {
        // Own runtime: the runner calls the sink from a plain (blocking) thread.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let client = config.client();
        let exists = rt
            .block_on(tokio::time::timeout(
                QUERY_TIMEOUT,
                client
                    .query(
                        "SELECT count() FROM (
                            SELECT 1 FROM events WHERE run_id = ? LIMIT 1 UNION ALL
                            SELECT 1 FROM path_timeseries WHERE run_id = ? LIMIT 1 UNION ALL
                            SELECT 1 FROM liquidations WHERE run_id = ? LIMIT 1 UNION ALL
                            SELECT 1 FROM path_summary WHERE run_id = ? LIMIT 1)",
                    )
                    .bind(run_id)
                    .bind(run_id)
                    .bind(run_id)
                    .bind(run_id)
                    .fetch_one::<u64>(),
            ))
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "ClickHouse query timed out"))?
            .map_err(io::Error::other)?;
        if exists > 0 {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("ClickHouse already has rows of run_id {run_id:?}"),
            ));
        }
        Ok(Self {
            batch_rows: BATCH_ROWS,
            run_id: run_id.into(),
            rt,
            client,
            events: Vec::new(),
            timeseries: Vec::new(),
            liquidations: Vec::new(),
            summaries: Vec::new(),
        })
    }

    fn pending(&self) -> usize {
        self.events.len() + self.timeseries.len() + self.liquidations.len() + self.summaries.len()
    }

    fn flush(&mut self) -> io::Result<()> {
        let c = &self.client;
        self.rt
            .block_on(async {
                insert(c, "events", &self.events).await?;
                insert(c, "path_timeseries", &self.timeseries).await?;
                insert(c, "liquidations", &self.liquidations).await?;
                insert(c, "path_summary", &self.summaries).await
            })
            .map_err(io_err)?;
        self.events.clear();
        self.timeseries.clear();
        self.liquidations.clear();
        self.summaries.clear();
        Ok(())
    }
}

async fn insert<T: RowOwned + RowWrite>(
    client: &Client,
    table: &str,
    rows: &[T],
) -> clickhouse::error::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    // No network call here (validation is off); the timeouts bound the INSERT itself.
    let mut insert = client
        .insert::<T>(table)
        .await?
        .with_timeouts(Some(SEND_TIMEOUT), Some(END_TIMEOUT));
    for row in rows {
        insert.write(row).await?;
    }
    insert.end().await
}

fn events(run_id: &str, path: u32, log: &EventLog<Event>) -> io::Result<Vec<EventRow>> {
    log.entries()
        .iter()
        .enumerate()
        .map(|(seq, e)| {
            Ok(EventRow {
                run_id: run_id.into(),
                path,
                seq: u32_of(seq)?,
                time_ms: e.time_ms,
                event: e.event.encode_to_vec().into(),
            })
        })
        .collect()
}

impl ResultSink for ClickHouseSink {
    fn write_batch(&mut self, b: &PathBatch) -> io::Result<u64> {
        let (id, path, m) = (&self.run_id, b.path, &b.metrics);
        let before = self.pending();
        if b.detail() {
            self.events.extend(events(id, path, &b.log)?);
            self.timeseries.extend(m.snapshots.iter().map(|s| {
                TimeseriesRow {
                    run_id: id.clone(),
                    path,
                    time_ms: s.time_ms,
                    reserves: s
                        .reserves
                        .iter()
                        .map(|r| {
                            (
                                u(&r.supplied),
                                u(&r.debt),
                                u(&r.cash),
                                u(&r.utilisation),
                                u(&r.liquidity_rate),
                                u(&r.variable_borrow_rate),
                                u(&r.deficit),
                                u(&r.treasury_accrued),
                                u(&r.treasury_fees),
                            )
                        })
                        .collect(),
                    prices: s
                        .prices
                        .iter()
                        .map(|p| {
                            (
                                u(&p.true_price),
                                u(&p.on_chain_price),
                                p.error_bps,
                                p.staleness_ms,
                            )
                        })
                        .collect(),
                    hf_buckets: s
                        .hf_buckets
                        .iter()
                        .map(|h| (h.accounts, u(&h.debt_usd)))
                        .collect(),
                    liquidatable_debt_usd: u(&s.liquidatable_debt_usd),
                    min_hf: u(&s.min_hf),
                }
            }));
            for l in &m.liquidations {
                self.liquidations.push(LiquidationRow {
                    run_id: id.clone(),
                    path,
                    time_ms: l.time_ms,
                    liquidator: l.liquidator,
                    borrower: l.borrower,
                    collateral: u32_of(l.collateral)?,
                    debt: u32_of(l.debt)?,
                    debt_repaid: u(&l.debt_repaid),
                    collateral_seized: u(&l.collateral_seized),
                    protocol_fee: u(&l.protocol_fee),
                    bad_debt: l.bad_debt,
                    debt_repaid_usd: u(&l.debt_repaid_usd),
                    collateral_seized_usd: u(&l.collateral_seized_usd),
                });
            }
        }
        let s = &m.summary;
        self.summaries.push(SummaryRow {
            run_id: id.clone(),
            path,
            deficit: us(&s.deficit),
            deficit_usd: u(&s.deficit_usd),
            insolvent_debt_usd: u(&s.insolvent_debt_usd),
            liquidations: s.liquidations,
            debt_repaid_usd: u(&s.debt_repaid_usd),
            collateral_seized_usd: u(&s.collateral_seized_usd),
            liquidators: s
                .liquidators
                .iter()
                .map(|l| (l.liquidations, u(&l.pnl_usd), us(&l.wallet)))
                .collect(),
            min_hf: u(&s.min_hf),
            max_abs_oracle_error_bps: s.max_abs_oracle_error_bps.clone(),
            max_staleness_ms: s.max_staleness_ms.clone(),
            withdrawals_served: s.withdrawals_served,
            withdrawals_failed: s.withdrawals_failed,
            withdrawals_unserved_usd: u(&s.withdrawals_unserved_usd),
            log_hash: b.log.hash(),
        });
        let rows = self.pending() - before;
        if self.pending() >= self.batch_rows {
            self.flush()?;
        }
        Ok(rows as u64)
    }

    fn finish(&mut self) -> io::Result<()> {
        self.flush()
    }

    fn discard(&mut self) -> io::Result<()> {
        self.events.clear();
        self.timeseries.clear();
        self.liquidations.clear();
        self.summaries.clear();
        let c = &self.client;
        for t in ["events", "path_timeseries", "liquidations", "path_summary"] {
            // Lightweight DELETE waits for its mutation by default; bound it like an INSERT.
            self.rt
                .block_on(tokio::time::timeout(
                    END_TIMEOUT,
                    c.query(&format!("DELETE FROM {t} WHERE run_id = ?"))
                        .bind(&self.run_id)
                        .execute(),
                ))
                .map_err(|_| {
                    io::Error::new(io::ErrorKind::TimedOut, "ClickHouse DELETE timed out")
                })?
                .map_err(io_err)?;
        }
        Ok(())
    }
}
