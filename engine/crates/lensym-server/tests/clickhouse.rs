//! Needs the compose ClickHouse (schema from infra/clickhouse/initdb) and
//! LENSYM_CLICKHOUSE_URL / _USER / _PASSWORD. Run with `cargo test -- --ignored`.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use clickhouse::Row;
use lensym_engine::EventLog;
use lensym_proto::v1::Scenario;
use lensym_runner::{FileSink, Outcome, run};
use lensym_server::clickhouse_sink::{ClickHouseConfig, ClickHouseSink};
use lensym_sim::Event;
use prost::Message;
use serde::Deserialize;
use serde_json::Value;

const PATHS: u32 = 4;
const SEED: u64 = 42;
const TABLES: [&str; 4] = ["events", "path_timeseries", "liquidations", "path_summary"];

#[derive(Row, Deserialize)]
struct PathHash {
    path: u32,
    log_hash: [u8; 32],
}

#[derive(Row, Deserialize)]
struct EventRow {
    time_ms: u64,
    event: bytes::Bytes,
}

fn scenario() -> Scenario {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scenarios/price-crash.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Numbers as strings: ClickHouse quotes 64-bit and wider integers, FileSink does not.
fn norm(v: Value) -> Value {
    match v {
        Value::Number(n) => Value::String(n.to_string()),
        Value::String(s) => Value::String(s),
        Value::Array(a) => Value::Array(a.into_iter().map(norm).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, norm(v))).collect()),
        v => v,
    }
}

/// Rows as sorted normalized JSON lines.
fn rows(text: &str) -> Vec<String> {
    let mut v: Vec<_> = text
        .lines()
        .map(|l| norm(serde_json::from_str(l).unwrap()).to_string())
        .collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs ClickHouse"]
async fn rows_match_file_sink_and_log_hashes() {
    let config = ClickHouseConfig::from_env().unwrap();
    let client = config.client();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let run_id = format!("it-{}-{nanos}", std::process::id());
    let root = std::env::temp_dir().join(format!("lensym-ch-{run_id}"));

    // The server calls sinks from a blocking thread of its runtime; do the same.
    let (id, cfg, dir) = (run_id.clone(), config.clone(), root.clone());
    let (ch, file, file_dir) = tokio::task::spawn_blocking(move || {
        let never = AtomicBool::new(false);
        let s = scenario();
        let mut sink = ClickHouseSink::create(&cfg, &id).unwrap();
        sink.batch_rows = 500; // several flushes mid-run
        let ch = run(&s, SEED, PATHS, 2, &mut sink, &never, |_| {}).unwrap();
        drop(sink);
        let err = ClickHouseSink::create(&cfg, &id).err().unwrap();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        let mut file = FileSink::create(&dir, &id).unwrap();
        let out = run(&s, SEED, PATHS, 2, &mut file, &never, |_| {}).unwrap();
        (ch, out, file.dir().to_path_buf())
    })
    .await
    .unwrap();
    assert_eq!(ch, file);
    let Outcome::Completed(summary) = ch else {
        panic!("{ch:?}")
    };

    let mut total = 0;
    for t in TABLES {
        let raw = match t {
            "events" => "REPLACE (lower(hex(event)) AS event)",
            "path_summary" => "REPLACE (lower(hex(log_hash)) AS log_hash)",
            _ => "",
        };
        let sql = format!("SELECT * {raw} FROM {t} WHERE run_id = ?");
        let bytes = client
            .query(&sql)
            .bind(&run_id)
            // Otherwise UInt256 inside tuples comes back unquoted, and lossy as f64.
            .with_setting("output_format_json_quote_64bit_integers", "1")
            .fetch_bytes("JSONEachRow")
            .unwrap()
            .collect()
            .await
            .unwrap();
        let got = rows(std::str::from_utf8(&bytes).unwrap());
        let want = rows(&std::fs::read_to_string(file_dir.join(format!("{t}.jsonl"))).unwrap());
        assert_eq!(got.len(), want.len(), "{t}");
        assert_eq!(got, want, "{t}");
        total += got.len();
    }
    assert_eq!(total as u64, summary.rows_written);

    // Each path's log, rebuilt from events in seq order, has the stored log_hash.
    let hashes: Vec<PathHash> = client
        .query("SELECT path, log_hash FROM path_summary WHERE run_id = ? ORDER BY path")
        .bind(&run_id)
        .fetch_all()
        .await
        .unwrap();
    assert_eq!(hashes.len(), PATHS as usize);
    for PathHash {
        path,
        log_hash: hash,
    } in hashes
    {
        let events: Vec<EventRow> = client
            .query("SELECT time_ms, event FROM events WHERE run_id = ? AND path = ? ORDER BY seq")
            .bind(&run_id)
            .bind(path)
            .fetch_all()
            .await
            .unwrap();
        let mut log = EventLog::<Event>::default();
        for EventRow { time_ms, event } in events {
            log.append(time_ms, Event::decode(event).unwrap());
        }
        assert_eq!(log.hash(), hash, "path {path}");
        assert_eq!(
            hash,
            lensym_sim::run(&scenario(), SEED, path).unwrap().1.hash()
        );
    }

    for t in TABLES {
        client
            .query(&format!("DELETE FROM {t} WHERE run_id = ?"))
            .bind(&run_id)
            .execute()
            .await
            .unwrap();
    }
    let _ = std::fs::remove_dir_all(root);
}
