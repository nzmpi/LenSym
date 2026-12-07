//! The gRPC `EngineService` (contract in `proto/lensym/v1/engine.proto`).
//!
//! Runs execute one at a time, in StartRun order; later runs wait in a queue. Each
//! run's state lives in a `watch` channel that every StreamProgress subscriber reads.
//! The last [`REMEMBERED_RUNS`] finished runs are kept in memory (not across restarts).

pub mod clickhouse_sink;

use std::collections::{HashMap, VecDeque};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clickhouse_sink::{ClickHouseConfig, ClickHouseSink};
use lensym_engine::hex;
use lensym_proto::v1::engine_service_server::EngineService;
use lensym_proto::v1::stream_progress_response::Update;
use lensym_proto::v1::{
    CancelRunRequest, CancelRunResponse, RunCancelled, RunFailure, RunProgress, StartRunRequest,
    StartRunResponse, StreamProgressRequest, StreamProgressResponse,
};
use lensym_runner::{FileSink, MAX_PATHS, Outcome, ResultSink, RunError};
use lensym_sim::AnyWorld;
use prost::Message;
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Set at build time from the `LENSYM_GIT_SHA` environment variable.
pub const GIT_SHA: &str = match option_env!("LENSYM_GIT_SHA") {
    Some(sha) => sha,
    None => "unknown",
};
pub const REMEMBERED_RUNS: usize = 1_000;
pub const MAX_RUN_ID_LEN: usize = 128;
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Opens the result sink of a run, given its run_id.
pub type SinkFactory<S> = Arc<dyn Fn(&str) -> io::Result<S> + Send + Sync>;

/// A [`FileSink`] run directory under `root`.
pub fn open_sink(root: PathBuf) -> SinkFactory<FileSink> {
    Arc::new(move |run_id| FileSink::create(&root, run_id))
}

/// A [`ClickHouseSink`] per run.
pub fn open_clickhouse_sink(config: ClickHouseConfig) -> SinkFactory<ClickHouseSink> {
    Arc::new(move |run_id| ClickHouseSink::create(&config, run_id))
}

#[derive(Clone, Default)]
struct State {
    /// `progress.started`: the run holds the run slot (false while queued).
    progress: RunProgress,
    terminal: Option<Update>,
}

struct Run {
    request: StartRunRequest,
    response: StartRunResponse,
    cancel: AtomicBool,
    state: watch::Sender<State>,
}

#[derive(Default)]
struct Runs {
    by_id: HashMap<String, Arc<Run>>,
    /// Finished run ids, oldest first.
    finished: VecDeque<String>,
}

struct Inner<S> {
    open_sink: SinkFactory<S>,
    remembered: usize,
    runs: Mutex<Runs>,
    /// One permit: one run at a time; tokio's semaphore is FIFO, so runs keep their order.
    slot: Semaphore,
    closing: AtomicBool,
}

pub struct Engine<S> {
    inner: Arc<Inner<S>>,
}

impl<S> Clone for Engine<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<S: ResultSink + Send + 'static> Engine<S> {
    /// `remembered`: how many finished runs to keep for idempotency and replay.
    pub fn new(open_sink: SinkFactory<S>, remembered: usize) -> Self {
        Self {
            inner: Arc::new(Inner {
                open_sink,
                remembered,
                runs: Mutex::default(),
                slot: Semaphore::new(1),
                closing: AtomicBool::new(false),
            }),
        }
    }

    /// Refuses new runs and cancels every queued or running one.
    pub fn cancel_all(&self) {
        let runs: Vec<_> = {
            // Under the runs lock, so a racing StartRun either sees `closing` or is cancelled.
            let runs = self.lock();
            self.inner.closing.store(true, Ordering::SeqCst);
            runs.by_id.values().cloned().collect()
        };
        for run in runs {
            self.inner.cancel(&run);
        }
    }

    /// Waits until no run is executing (after [`Engine::cancel_all`], until the running
    /// run's sink is finished).
    pub async fn wait_idle(&self) {
        let _permit = self.inner.slot.acquire().await;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Runs> {
        self.inner.runs.lock().expect("runs lock poisoned")
    }

    fn get(&self, run_id: &str) -> Result<Arc<Run>, Status> {
        self.lock()
            .by_id
            .get(run_id)
            .cloned()
            .ok_or_else(|| Status::not_found(format!("unknown run_id {run_id:?}")))
    }
}

impl<S: ResultSink + Send + 'static> Inner<S> {
    /// Sets the terminal update once (if `only_queued`, only for a run not started yet).
    fn end(&self, run: &Run, update: Update, only_queued: bool) {
        let set = run.state.send_if_modified(|s| {
            if s.terminal.is_some() || (only_queued && s.progress.started) {
                return false;
            }
            s.terminal = Some(update);
            true
        });
        if set {
            let mut runs = self.runs.lock().expect("runs lock poisoned");
            runs.finished.push_back(run.request.run_id.clone());
            while runs.finished.len() > self.remembered {
                let old = runs.finished.pop_front().expect("non-empty");
                runs.by_id.remove(&old);
            }
        }
    }

    fn cancel(&self, run: &Run) {
        run.cancel.store(true, Ordering::SeqCst);
        // A queued run ends now; a running one ends when the runner stops.
        self.end(run, Update::Cancelled(RunCancelled {}), true);
    }

    async fn execute(self: Arc<Self>, run: Arc<Run>) {
        let _permit = self.slot.acquire().await.expect("semaphore never closed");
        let start = run.state.send_if_modified(|s| {
            s.progress.started = s.terminal.is_none();
            s.progress.started
        });
        if !start {
            return; // cancelled while queued
        }
        let (inner, r) = (self.clone(), run.clone());
        let update = tokio::task::spawn_blocking(move || inner.execute_blocking(&r))
            .await
            .unwrap_or_else(|e| failure(format!("engine task: {e}")));
        self.end(&run, update, false);
    }

    fn execute_blocking(&self, run: &Run) -> Update {
        let req = &run.request;
        let scenario = req.scenario.as_ref().expect("validated in StartRun");
        let mut sink = match (self.open_sink)(&req.run_id) {
            Ok(sink) => sink,
            Err(e) => return failure(format!("result sink: {e}")),
        };
        let mut completed = 0;
        let mut last = Instant::now();
        let on_progress = |n| {
            completed = n;
            if last.elapsed() >= PROGRESS_EVERY {
                last = Instant::now();
                run.state.send_modify(|s| s.progress.paths_completed = n);
            }
        };
        // Worker panics come out of the runner's thread::scope as a panic here.
        let result = catch_unwind(AssertUnwindSafe(|| {
            lensym_runner::run(
                scenario,
                req.master_seed,
                req.num_paths,
                0,
                &mut sink,
                &run.cancel,
                on_progress,
            )
        }));
        run.state
            .send_modify(|s| s.progress.paths_completed = completed);
        // A timed-out INSERT may still commit on the server, after the delete below.
        let timed_out =
            matches!(&result, Ok(Err(RunError::Sink(e))) if e.kind() == io::ErrorKind::TimedOut);
        let update = match result {
            Ok(Ok(Outcome::Completed(summary))) => Update::Summary(summary),
            Ok(Ok(Outcome::Cancelled { .. })) => Update::Cancelled(RunCancelled {}),
            Ok(Err(e)) => failure(e.to_string()),
            Err(panic) => {
                // Flush the rows written before the panic; the run fails either way.
                let _ = catch_unwind(AssertUnwindSafe(|| sink.finish()));
                let msg = panic
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_default();
                failure(format!("engine panic: {msg}"))
            }
        };
        if matches!(update, Update::Summary(_)) {
            return update;
        }
        // A cancelled or failed run's partial rows are deleted; if that fails the run
        // fails, so its rows are not mistaken for a clean cancel.
        let ended = match &update {
            Update::Failure(f) => f.message.clone(),
            _ => "cancelled".into(),
        };
        match catch_unwind(AssertUnwindSafe(|| sink.discard())) {
            Ok(Ok(())) if timed_out => failure(format!(
                "{ended}; rows may remain (a timed-out INSERT can commit after the delete)"
            )),
            Ok(Ok(())) => update,
            Ok(Err(e)) => failure(format!(
                "{ended}; deleting partial rows failed, rows may remain: {e}"
            )),
            Err(_) => failure(format!("{ended}; deleting partial rows panicked")),
        }
    }
}

fn failure(message: String) -> Update {
    Update::Failure(RunFailure { message })
}

fn validate(req: &StartRunRequest) -> Result<(), Status> {
    let bad = |m: String| Err(Status::invalid_argument(m));
    // Run ids name sink locations (a directory for FileSink), so the charset is narrow.
    let id = &req.run_id;
    let id_ok = (1..=MAX_RUN_ID_LEN).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !id_ok {
        return bad(format!(
            "run_id must be 1..={MAX_RUN_ID_LEN} chars of [A-Za-z0-9_-]"
        ));
    }
    if req.num_paths == 0 || req.num_paths > MAX_PATHS {
        return bad(format!("num_paths must be 1..={MAX_PATHS}"));
    }
    let Some(scenario) = &req.scenario else {
        return bad("scenario is required".into());
    };
    match AnyWorld::new(scenario) {
        Ok(_) => Ok(()),
        Err(e) => bad(format!("invalid scenario: {e}")),
    }
}

#[tonic::async_trait]
impl<S: ResultSink + Send + 'static> EngineService for Engine<S> {
    async fn start_run(
        &self,
        request: Request<StartRunRequest>,
    ) -> Result<Response<StartRunResponse>, Status> {
        let req = request.into_inner();
        validate(&req)?;
        let scenario = req.scenario.as_ref().expect("validated");
        let response = StartRunResponse {
            engine_version: ENGINE_VERSION.into(),
            git_sha: GIT_SHA.into(),
            scenario_hash: hex(&Sha256::digest(scenario.encode_to_vec())),
        };
        let run = {
            let mut runs = self.lock();
            if self.inner.closing.load(Ordering::SeqCst) {
                return Err(Status::unavailable("engine is shutting down"));
            }
            if let Some(run) = runs.by_id.get(&req.run_id) {
                return if run.request == req {
                    Ok(Response::new(run.response.clone()))
                } else {
                    Err(Status::already_exists(format!(
                        "run_id {:?} exists with a different request",
                        req.run_id
                    )))
                };
            }
            let state = State {
                progress: RunProgress {
                    paths_completed: 0,
                    paths_total: req.num_paths,
                    started: false,
                },
                ..State::default()
            };
            let run = Arc::new(Run {
                request: req,
                response: response.clone(),
                cancel: AtomicBool::new(false),
                state: watch::Sender::new(state),
            });
            runs.by_id.insert(run.request.run_id.clone(), run.clone());
            run
        };
        tokio::spawn(self.inner.clone().execute(run));
        Ok(Response::new(response))
    }

    type StreamProgressStream = ReceiverStream<Result<StreamProgressResponse, Status>>;

    async fn stream_progress(
        &self,
        request: Request<StreamProgressRequest>,
    ) -> Result<Response<Self::StreamProgressStream>, Status> {
        let run = self.get(&request.into_inner().run_id)?;
        let (tx, rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let msg = |update| {
                Ok(StreamProgressResponse {
                    run_id: run.request.run_id.clone(),
                    update: Some(update),
                })
            };
            let mut state = run.state.subscribe();
            let mut sent = None;
            loop {
                let s = state.borrow_and_update().clone();
                if let Some(terminal) = s.terminal {
                    // A live subscriber gets the final progress; a replay only the terminal.
                    if sent.is_some() && sent != Some(s.progress) {
                        let _ = tx.send(msg(Update::Progress(s.progress))).await;
                    }
                    let _ = tx.send(msg(terminal)).await;
                    return;
                }
                if sent != Some(s.progress) {
                    if tx.send(msg(Update::Progress(s.progress))).await.is_err() {
                        return; // client went away
                    }
                    sent = Some(s.progress);
                }
                // `run` is held here, so the sender outlives this loop.
                state.changed().await.expect("sender alive");
            }
        });
        Ok(Response::new(ReceiverStream::new(rx)))
    }

    async fn cancel_run(
        &self,
        request: Request<CancelRunRequest>,
    ) -> Result<Response<CancelRunResponse>, Status> {
        let run = self.get(&request.into_inner().run_id)?;
        self.inner.cancel(&run);
        Ok(Response::new(CancelRunResponse {}))
    }
}
