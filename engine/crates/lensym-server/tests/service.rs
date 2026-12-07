use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use lensym_engine::hex;
use lensym_proto::v1::engine_service_client::EngineServiceClient;
use lensym_proto::v1::engine_service_server::EngineServiceServer;
use lensym_proto::v1::stream_progress_response::Update;
use lensym_proto::v1::{
    CancelRunRequest, MorphoIrm, MorphoMarket, RunProgress, Scenario, StartRunRequest,
    StreamProgressRequest, StreamProgressResponse,
};
use lensym_runner::{MAX_PATHS, PathBatch, ResultSink};
use lensym_server::{ENGINE_VERSION, Engine, GIT_SHA, SinkFactory, open_sink};
use prost::Message;
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::Code;
use tonic::transport::{Channel, Server};

type Client = EngineServiceClient<Channel>;

fn scenario() -> Scenario {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scenarios/price-crash.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensym-server-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn req(run_id: &str, num_paths: u32) -> StartRunRequest {
    StartRunRequest {
        run_id: run_id.into(),
        scenario: Some(scenario()),
        master_seed: 7,
        num_paths,
    }
}

async fn serve<S: ResultSink + Send + 'static>(
    sinks: SinkFactory<S>,
    remembered: usize,
) -> (Client, Engine<S>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let engine = Engine::new(sinks, remembered);
    tokio::spawn(
        Server::builder()
            .add_service(EngineServiceServer::new(engine.clone()))
            .serve_with_incoming(TcpListenerStream::new(listener)),
    );
    let client = EngineServiceClient::connect(format!("http://{addr}"))
        .await
        .unwrap();
    (client, engine)
}

async fn stream(c: &mut Client, run_id: &str) -> Result<Vec<Update>, tonic::Status> {
    let req = StreamProgressRequest {
        run_id: run_id.into(),
    };
    let mut s = c.stream_progress(req).await?.into_inner();
    let mut out = Vec::new();
    while let Some(m) = s.message().await? {
        assert_eq!(m.run_id, run_id);
        out.push(m.update.unwrap());
    }
    Ok(out)
}

/// All but the last are progress; the last is the one terminal message.
fn terminal(updates: &[Update]) -> &Update {
    let (last, rest) = updates.split_last().unwrap();
    assert!(
        rest.iter().all(|u| matches!(u, Update::Progress(_))),
        "{rest:?}"
    );
    assert!(!matches!(last, Update::Progress(_)));
    last
}

async fn cancel(c: &mut Client, run_id: &str) {
    c.cancel_run(CancelRunRequest {
        run_id: run_id.into(),
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn run_completes_and_replays() {
    let root = tmp("complete");
    let (mut c, _) = serve(open_sink(root.clone()), 10).await;
    let resp = c.start_run(req("a", 3)).await.unwrap().into_inner();
    assert_eq!(resp.engine_version, ENGINE_VERSION);
    assert_eq!(resp.git_sha, GIT_SHA);
    assert_eq!(
        resp.scenario_hash,
        hex(&Sha256::digest(scenario().encode_to_vec()))
    );

    let updates = stream(&mut c, "a").await.unwrap();
    let Update::Summary(summary) = terminal(&updates).clone() else {
        panic!("{updates:?}")
    };
    if updates.len() > 1 {
        let Update::Progress(p) = &updates[updates.len() - 2] else {
            unreachable!()
        };
        assert_eq!(
            *p,
            RunProgress {
                paths_completed: 3,
                paths_total: 3,
                started: true,
            }
        );
    }
    assert_eq!(summary.paths_completed, 3);
    assert_eq!(summary.result_hash.len(), 64);
    assert!(summary.rows_written > 0);
    assert!(root.join("a/path_summary.jsonl").exists());

    // Replay: only the terminal message.
    assert_eq!(
        stream(&mut c, "a").await.unwrap(),
        vec![Update::Summary(summary)]
    );
    // Idempotent StartRun; a different request under the same id is refused.
    assert_eq!(c.start_run(req("a", 3)).await.unwrap().into_inner(), resp);
    let err = c.start_run(req("a", 4)).await.unwrap_err();
    assert_eq!(err.code(), Code::AlreadyExists);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn bad_requests_are_rejected() {
    let root = tmp("bad");
    let (mut c, _) = serve(open_sink(root.clone()), 10).await;
    let mut no_scenario = req("x", 1);
    no_scenario.scenario = None;
    let mut bad_scenario = req("x", 1);
    bad_scenario.scenario.as_mut().unwrap().assets.clear();
    for r in [
        req("", 1),
        req("run.1", 1),
        req("../x", 1),
        req(&"a".repeat(129), 1),
        req("x", 0),
        req("x", MAX_PATHS + 1),
        no_scenario,
        bad_scenario,
    ] {
        let err = c.start_run(r).await.unwrap_err();
        assert_eq!(err.code(), Code::InvalidArgument, "{err:?}");
    }
    // A Morpho scenario is validated as one.
    let mut morpho = req("x", 1);
    let s = morpho.scenario.as_mut().unwrap();
    s.assets.iter_mut().for_each(|a| a.reserve = None);
    s.positions.clear();
    s.withdrawals.clear();
    s.morpho_markets = vec![MorphoMarket {
        name: "m".into(),
        loan_asset: s.assets[1].symbol.clone(),
        collateral_asset: s.assets[0].symbol.clone(),
        lltv: "1000000000000000000".into(),
        fee: "0".into(),
        irm: MorphoIrm::AdaptiveCurve as i32,
    }];
    let err = c.start_run(morpho).await.unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);
    assert!(err.message().contains("morpho_markets.lltv"), "{err:?}");
    assert_eq!(
        stream(&mut c, "x").await.unwrap_err().code(),
        Code::NotFound
    );
    let err = c
        .cancel_run(CancelRunRequest { run_id: "x".into() })
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::NotFound);
    let _ = std::fs::remove_dir_all(root);
}

/// Starts a long run and waits until it has written a path (it holds the run slot).
async fn start_long(c: &mut Client, run_id: &str) -> tonic::Streaming<StreamProgressResponse> {
    c.start_run(req(run_id, 100_000)).await.unwrap();
    let mut s = c
        .stream_progress(StreamProgressRequest {
            run_id: run_id.into(),
        })
        .await
        .unwrap()
        .into_inner();
    loop {
        match s.message().await.unwrap().unwrap().update.unwrap() {
            Update::Progress(p) if p.paths_completed > 0 => return s,
            Update::Progress(_) => {}
            u => panic!("{u:?}"),
        }
    }
}

#[tokio::test]
async fn shutdown_cancels_runs_and_refuses_new_ones() {
    let root = tmp("shutdown");
    let (mut c, engine) = serve(open_sink(root.clone()), 10).await;
    let mut s = start_long(&mut c, "long").await;
    engine.cancel_all();
    engine.wait_idle().await;
    let mut rest = Vec::new();
    while let Some(m) = s.message().await.unwrap() {
        rest.push(m.update.unwrap());
    }
    assert_eq!(terminal(&rest), &Update::Cancelled(Default::default()));
    let err = c.start_run(req("late", 1)).await.unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn cancel_running_and_queued_runs() {
    let root = tmp("cancel");
    let (mut c, _) = serve(open_sink(root.clone()), 10).await;
    c.start_run(req("long", 100_000)).await.unwrap();
    let mut s = c
        .stream_progress(StreamProgressRequest {
            run_id: "long".into(),
        })
        .await
        .unwrap()
        .into_inner();
    // Wait until "long" has written a path: it is running and holds the run slot.
    loop {
        match s.message().await.unwrap().unwrap().update.unwrap() {
            Update::Progress(p) if p.paths_completed > 0 => {
                assert!(p.started);
                break;
            }
            Update::Progress(_) => {}
            u => panic!("{u:?}"),
        }
    }
    c.start_run(req("queued", 1)).await.unwrap();
    let mut q = c
        .stream_progress(StreamProgressRequest {
            run_id: "queued".into(),
        })
        .await
        .unwrap()
        .into_inner();
    let first = q.message().await.unwrap().unwrap().update.unwrap();
    assert_eq!(
        first,
        Update::Progress(RunProgress {
            paths_completed: 0,
            paths_total: 1,
            started: false,
        }),
        "a queued run reports started: false"
    );
    cancel(&mut c, "queued").await;
    let updates = stream(&mut c, "queued").await.unwrap();
    assert_eq!(terminal(&updates), &Update::Cancelled(Default::default()));
    assert!(
        !root.join("queued").exists(),
        "a queued run never opens its sink"
    );

    cancel(&mut c, "long").await;
    let mut rest = Vec::new();
    while let Some(m) = s.message().await.unwrap() {
        rest.push(m.update.unwrap());
    }
    assert_eq!(terminal(&rest), &Update::Cancelled(Default::default()));
    // Cancelling a finished run is a no-op.
    cancel(&mut c, "long").await;
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn sink_failures_and_panics_end_in_run_failure() {
    let root = tmp("fail");
    std::fs::create_dir_all(root.join("taken")).unwrap();
    let (mut c, _) = serve(open_sink(root.clone()), 10).await;
    c.start_run(req("taken", 1)).await.unwrap();
    let updates = stream(&mut c, "taken").await.unwrap();
    assert!(
        matches!(terminal(&updates), Update::Failure(_)),
        "{updates:?}"
    );

    let finished = Arc::new(AtomicBool::new(false));
    let f = finished.clone();
    let (mut c, _) = serve(Arc::new(move |_: &str| Ok(Panicky(f.clone()))), 10).await;
    c.start_run(req("p", 4)).await.unwrap();
    let updates = stream(&mut c, "p").await.unwrap();
    let Update::Failure(failure) = terminal(&updates) else {
        panic!("{updates:?}")
    };
    assert!(failure.message.contains("boom"), "{failure:?}");
    assert!(
        failure
            .message
            .contains("deleting partial rows failed, rows may remain: delete refused"),
        "{failure:?}"
    );
    assert!(
        finished.load(Ordering::SeqCst),
        "sink finished after the panic"
    );
    // The server is still up.
    c.start_run(req("q", 1)).await.unwrap();
    let _ = std::fs::remove_dir_all(root);
}

struct Panicky(Arc<AtomicBool>);

impl ResultSink for Panicky {
    fn write_batch(&mut self, _: &PathBatch) -> io::Result<u64> {
        panic!("boom")
    }
    fn finish(&mut self) -> io::Result<()> {
        self.0.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn discard(&mut self) -> io::Result<()> {
        Err(io::Error::other("delete refused"))
    }
}

/// Counts discards.
struct Discards(Arc<AtomicU32>);

impl ResultSink for Discards {
    fn write_batch(&mut self, _: &PathBatch) -> io::Result<u64> {
        Ok(1)
    }
    fn finish(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn discard(&mut self) -> io::Result<()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[tokio::test]
async fn cancelled_runs_discard_their_rows_completed_runs_keep_them() {
    let discards = Arc::new(AtomicU32::new(0));
    let d = discards.clone();
    let (mut c, _) = serve(Arc::new(move |_: &str| Ok(Discards(d.clone()))), 10).await;
    c.start_run(req("done", 2)).await.unwrap();
    let updates = stream(&mut c, "done").await.unwrap();
    assert!(matches!(terminal(&updates), Update::Summary(_)));
    assert_eq!(discards.load(Ordering::SeqCst), 0);

    let mut s = start_long(&mut c, "long").await;
    cancel(&mut c, "long").await;
    let mut rest = Vec::new();
    while let Some(m) = s.message().await.unwrap() {
        rest.push(m.update.unwrap());
    }
    assert_eq!(terminal(&rest), &Update::Cancelled(Default::default()));
    assert_eq!(discards.load(Ordering::SeqCst), 1);
}

/// Every write times out; the delete succeeds.
struct TimesOut;

impl ResultSink for TimesOut {
    fn write_batch(&mut self, _: &PathBatch) -> io::Result<u64> {
        Err(io::Error::new(io::ErrorKind::TimedOut, "insert timed out"))
    }
    fn finish(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn sink_timeout_says_rows_may_remain() {
    let (mut c, _) = serve(Arc::new(|_: &str| Ok(TimesOut)), 10).await;
    c.start_run(req("t", 1)).await.unwrap();
    let updates = stream(&mut c, "t").await.unwrap();
    let Update::Failure(f) = terminal(&updates) else {
        panic!("{updates:?}")
    };
    assert!(f.message.contains("insert timed out"), "{f:?}");
    assert!(f.message.contains("rows may remain"), "{f:?}");
}

#[tokio::test]
async fn only_the_last_finished_runs_are_remembered() {
    let root = tmp("evict");
    let (mut c, _) = serve(open_sink(root.clone()), 1).await;
    for id in ["r1", "r2"] {
        c.start_run(req(id, 1)).await.unwrap();
        stream(&mut c, id).await.unwrap();
    }
    assert_eq!(
        stream(&mut c, "r1").await.unwrap_err().code(),
        Code::NotFound
    );
    assert!(matches!(
        stream(&mut c, "r2").await.unwrap()[..],
        [Update::Summary(_)]
    ));
    let _ = std::fs::remove_dir_all(root);
}
