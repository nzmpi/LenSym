-- ClickHouse result tables, the only owner of their layout. Run by the image's entrypoint
-- only when the data volume is empty; must stay idempotent.
-- Every row carries run_id (same rule as Postgres runs.id) and path, so a failed or
-- cancelled run's rows can be removed with: DELETE FROM lensym.<table> WHERE run_id = ...
-- U256 values are UInt256. sum() over UInt256 wraps on overflow; min_hf uses U256::MAX
-- for "no debt", so aggregate it with min() only.

CREATE DATABASE IF NOT EXISTS lensym;

-- One row per event-log entry; seq is the entry's position, so the log (and its hash)
-- can be rebuilt in order. event is the raw prost encoding.
CREATE TABLE IF NOT EXISTS lensym.events
(
    run_id String,
    path UInt32,
    seq UInt32,
    time_ms UInt64,
    event String
)
ENGINE = MergeTree
ORDER BY (run_id, path, seq);

-- One row per snapshot. Arrays are per reserve / per asset / per HF bucket, in order.
CREATE TABLE IF NOT EXISTS lensym.path_timeseries
(
    run_id String,
    path UInt32,
    time_ms UInt64,
    reserves Array(Tuple(
        supplied UInt256,
        debt UInt256,
        cash UInt256,
        utilisation UInt256,
        liquidity_rate UInt256,
        variable_borrow_rate UInt256,
        deficit UInt256,
        treasury_accrued UInt256,
        treasury_fees UInt256)),
    prices Array(Tuple(
        true_price UInt256,
        on_chain_price UInt256,
        error_bps Int64,
        staleness_ms UInt64)),
    hf_buckets Array(Tuple(
        accounts UInt32,
        debt_usd UInt256)),
    liquidatable_debt_usd UInt256,
    min_hf UInt256
)
ENGINE = MergeTree
ORDER BY (run_id, path, time_ms);

CREATE TABLE IF NOT EXISTS lensym.liquidations
(
    run_id String,
    path UInt32,
    time_ms UInt64,
    liquidator UInt32,
    borrower UInt32,
    collateral UInt32,
    debt UInt32,
    debt_repaid UInt256,
    collateral_seized UInt256,
    protocol_fee UInt256,
    bad_debt Bool,
    debt_repaid_usd UInt256,
    collateral_seized_usd UInt256
)
ENGINE = MergeTree
ORDER BY (run_id, path, time_ms);

-- One row per path; run-level metrics are GROUP BY run_id queries over it.
CREATE TABLE IF NOT EXISTS lensym.path_summary
(
    run_id String,
    path UInt32,
    deficit Array(UInt256),
    deficit_usd UInt256,
    insolvent_debt_usd UInt256,
    liquidations UInt64,
    debt_repaid_usd UInt256,
    collateral_seized_usd UInt256,
    liquidators Array(Tuple(
        liquidations UInt64,
        pnl_usd UInt256,
        wallet Array(UInt256))),
    min_hf UInt256,
    max_abs_oracle_error_bps Array(UInt64),
    max_staleness_ms Array(UInt64),
    withdrawals_served UInt32,
    withdrawals_failed UInt32,
    withdrawals_unserved_usd UInt256,
    log_hash FixedString(32)
)
ENGINE = MergeTree
ORDER BY (run_id, path);
