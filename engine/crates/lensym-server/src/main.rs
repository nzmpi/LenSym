//! `lensym-server`: serves `EngineService` over gRPC.
//!
//! Environment: `LENSYM_ENGINE_ADDR` (default `127.0.0.1:50051`) and `LENSYM_SINK`, where
//! rows go: `file` (default) writes run directories under `LENSYM_RESULTS_DIR` (default
//! `./results`); `clickhouse` writes to the `lensym` database at `LENSYM_CLICKHOUSE_URL`
//! as `LENSYM_CLICKHOUSE_USER` / `LENSYM_CLICKHOUSE_PASSWORD` (all three required).
//! It also serves the standard `grpc.health.v1.Health` service.
//! On SIGTERM or Ctrl-C it cancels all runs, finishes the running run's sink, and exits.

use std::net::SocketAddr;
use std::path::PathBuf;

use lensym_proto::v1::engine_service_server::EngineServiceServer;
use lensym_runner::ResultSink;
use lensym_server::clickhouse_sink::ClickHouseConfig;
use lensym_server::{
    ENGINE_VERSION, Engine, GIT_SHA, REMEMBERED_RUNS, SinkFactory, open_clickhouse_sink, open_sink,
};
use tokio::signal::unix::{SignalKind, signal};
use tonic::transport::Server;

type Error = Box<dyn std::error::Error>;

#[tokio::main]
async fn main() -> Result<(), Error> {
    let addr: SocketAddr = std::env::var("LENSYM_ENGINE_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:50051".into())
        .parse()?;
    match std::env::var("LENSYM_SINK").as_deref().unwrap_or("file") {
        "file" => {
            let results =
                std::env::var_os("LENSYM_RESULTS_DIR").map_or("results".into(), PathBuf::from);
            serve(addr, "file", open_sink(results)).await
        }
        "clickhouse" => {
            let sink = open_clickhouse_sink(ClickHouseConfig::from_env()?);
            serve(addr, "clickhouse", sink).await
        }
        other => Err(format!("LENSYM_SINK must be file or clickhouse, got {other:?}").into()),
    }
}

async fn serve<S: ResultSink + Send + 'static>(
    addr: SocketAddr,
    sink_name: &str,
    open: SinkFactory<S>,
) -> Result<(), Error> {
    let engine = Engine::new(open, REMEMBERED_RUNS);
    let mut term = signal(SignalKind::terminate())?;

    eprintln!("lensym-server {ENGINE_VERSION} ({GIT_SHA}) listening on {addr}, sink {sink_name}");
    let stopping = engine.clone();
    // Standard grpc.health.v1 service; the overall ("") status is SERVING while the server is up.
    let (_, health) = tonic_health::server::health_reporter();
    Server::builder()
        .add_service(health)
        .add_service(EngineServiceServer::new(engine.clone()))
        .serve_with_shutdown(addr, async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            eprintln!("shutting down: cancelling runs");
            stopping.cancel_all();
        })
        .await?;
    engine.wait_idle().await;
    Ok(())
}
